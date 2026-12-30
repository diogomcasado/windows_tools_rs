//! Reads and changes the DNS servers of the active network connections.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GetBestInterface, GetIfEntry2, GAA_FLAG_INCLUDE_GATEWAYS,
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
    IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
};

use crate::runner::{self, Logger};
use crate::sysinfo::open_hklm;

const ERROR_SUCCESS: u32 = 0;
const ERROR_BUFFER_OVERFLOW: u32 = 111;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DnsChoice {
    Cloudflare,
    Google,
    Quad9,
    /// The servers the router hands out, which is the Windows default.
    Automatic,
}

struct Servers {
    v4: [Ipv4Addr; 2],
    v6: [Ipv6Addr; 2],
}

impl DnsChoice {
    const ALL: [Self; 4] = [Self::Cloudflare, Self::Google, Self::Quad9, Self::Automatic];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cloudflare => "Cloudflare",
            Self::Google => "Google",
            Self::Quad9 => "Quad9",
            Self::Automatic => "Automatic",
        }
    }

    /// `None` for automatic.
    fn servers(self) -> Option<Servers> {
        let v6 = |a, b, c, last| Ipv6Addr::new(a, b, c, 0, 0, 0, 0, last);
        match self {
            Self::Cloudflare => Some(Servers {
                v4: [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(1, 0, 0, 1)],
                v6: [
                    v6(0x2606, 0x4700, 0x4700, 0x1111),
                    v6(0x2606, 0x4700, 0x4700, 0x1001),
                ],
            }),
            Self::Google => Some(Servers {
                v4: [Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(8, 8, 4, 4)],
                v6: [
                    v6(0x2001, 0x4860, 0x4860, 0x8888),
                    v6(0x2001, 0x4860, 0x4860, 0x8844),
                ],
            }),
            Self::Quad9 => Some(Servers {
                v4: [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(149, 112, 112, 112)],
                v6: [v6(0x2620, 0xfe, 0, 0xfe), v6(0x2620, 0xfe, 0, 0x9)],
            }),
            Self::Automatic => None,
        }
    }
}

/// What the active connections use now.
pub struct DnsStatus {
    /// `None` when the servers are not one of the choices the app offers.
    pub choice: Option<DnsChoice>,
    pub servers: Vec<IpAddr>,
}

impl DnsStatus {
    /// `None` without an active connection.
    pub fn read() -> Option<Self> {
        let adapters = active_adapters();
        let first = adapters.first()?;
        let v4: Vec<IpAddr> = first.in_use.iter().copied().filter(IpAddr::is_ipv4).collect();
        Some(Self {
            choice: current_choice(&adapters),
            servers: if v4.is_empty() { first.in_use.clone() } else { v4 },
        })
    }

    /// "Google (8.8.8.8, 8.8.4.4)"
    pub fn describe(&self) -> String {
        let name = self.choice.map_or("Custom", DnsChoice::name);
        if self.servers.is_empty() {
            name.to_owned()
        } else {
            format!("{name} ({})", join(&self.servers))
        }
    }
}

struct Adapter {
    name: String,
    /// Interface indexes; 0 when that protocol is disabled.
    v4_index: u32,
    v6_index: u32,
    physical: bool,
    /// Servers set by hand; empty when they are automatic.
    fixed_v4: Vec<IpAddr>,
    fixed_v6: Vec<IpAddr>,
    in_use: Vec<IpAddr>,
}

impl Adapter {
    fn uses(&self, choice: DnsChoice) -> bool {
        match choice.servers() {
            None => self.fixed_v4.is_empty() && self.fixed_v6.is_empty(),
            Some(servers) => {
                let v4_matches = self.v4_index == 0 || self.fixed_v4 == servers.v4.map(IpAddr::V4);
                // Without fixed IPv6 servers it still counts, as long as the
                // router is not handing out others that Windows would use.
                let v6_matches = self.v6_index == 0
                    || self.fixed_v6 == servers.v6.map(IpAddr::V6)
                    || (self.fixed_v6.is_empty() && !self.in_use.iter().any(IpAddr::is_ipv6));
                v4_matches && v6_matches
            }
        }
    }
}

fn current_choice(adapters: &[Adapter]) -> Option<DnsChoice> {
    DnsChoice::ALL
        .into_iter()
        .find(|&choice| adapters.iter().all(|adapter| adapter.uses(choice)))
}

/// Changes the DNS servers of every active connection. Called on a worker thread.
pub fn apply(log: &Logger, choice: DnsChoice) {
    let adapters = active_adapters();
    if adapters.is_empty() {
        log.line("No active Ethernet or Wi-Fi connection was found.");
        return;
    }

    for adapter in &adapters {
        // Kept in the log so that servers set by hand can be put back.
        let fixed = [adapter.fixed_v4.as_slice(), adapter.fixed_v6.as_slice()].concat();
        let previous = if fixed.is_empty() {
            "automatic".to_owned()
        } else {
            join(&fixed)
        };
        log.line(format!("{} - previous DNS: {previous}", adapter.name));

        for args in netsh_commands(adapter.v4_index, adapter.v6_index, choice) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            runner::run(log, "netsh", &args);
        }
    }
    runner::run(log, "ipconfig", &["/flushdns"]);

    // Read the settings back instead of trusting the exit codes.
    let adapters = active_adapters();
    if !adapters.is_empty() && adapters.iter().all(|adapter| adapter.uses(choice)) {
        log.line(format!("DNS is now set to {}.", choice.name()));
    } else {
        log.line("The DNS was not changed completely. See the messages above.");
    }
}

fn netsh_commands(v4_index: u32, v6_index: u32, choice: DnsChoice) -> Vec<Vec<String>> {
    let servers = choice.servers();
    let v4 = servers.as_ref().map(|s| s.v4.map(|ip| ip.to_string()));
    let v6 = servers.as_ref().map(|s| s.v6.map(|ip| ip.to_string()));

    let mut commands = Vec::new();
    for (protocol, index, servers) in [("ipv4", v4_index, v4), ("ipv6", v6_index, v6)] {
        if index == 0 {
            continue;
        }
        let mut command = |verb: &str, options: &[String]| {
            let mut args: Vec<String> = ["interface", protocol, verb, "dnsservers"]
                .map(String::from)
                .to_vec();
            args.push(format!("name={index}"));
            args.extend_from_slice(options);
            commands.push(args);
        };
        match servers {
            None => command("set", &["source=dhcp".into()]),
            Some([first, second]) => {
                command(
                    "set",
                    &[
                        "source=static".into(),
                        format!("address={first}"),
                        "validate=no".into(),
                    ],
                );
                command(
                    "add",
                    &[
                        format!("address={second}"),
                        "index=2".into(),
                        "validate=no".into(),
                    ],
                );
            }
        }
    }
    commands
}

/// The Ethernet and Wi-Fi connections that reach the internet.
///
/// VPN adapters can look like Ethernet and have a gateway too (Radmin VPN does),
/// so only physical adapters count. Without any (a Hyper-V virtual switch, for
/// example), it is the one Windows uses to reach the internet.
fn active_adapters() -> Vec<Adapter> {
    let mut adapters = connected_adapters();
    if adapters.iter().any(|adapter| adapter.physical) {
        adapters.retain(|adapter| adapter.physical);
    } else {
        let mut best = 0;
        // SAFETY: `best` is valid for the call. The address reads the same in any byte order.
        let result = unsafe { GetBestInterface(u32::from_ne_bytes([8, 8, 8, 8]), &mut best) };
        adapters.retain(|adapter| result == ERROR_SUCCESS && adapter.v4_index == best);
    }
    adapters
}

/// Ethernet and Wi-Fi adapters that are up and have a gateway.
fn connected_adapters() -> Vec<Adapter> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size = 16 * 1024u32;
    let mut buffer: Vec<u64>;
    loop {
        // u64 elements give the alignment the structures need.
        buffer = vec![0; (size as usize).div_ceil(8)];
        // SAFETY: the buffer holds at least `size` bytes.
        let result = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        match result {
            ERROR_SUCCESS => break,
            ERROR_BUFFER_OVERFLOW => continue,
            _ => return Vec::new(),
        }
    }

    let mut adapters = Vec::new();
    let mut next: *const IP_ADAPTER_ADDRESSES_LH = buffer.as_ptr().cast();
    // SAFETY: Windows filled the buffer with a null-terminated linked list whose
    // pointers stay inside it, and the buffer outlives this loop.
    while let Some(entry) = unsafe { next.as_ref() } {
        next = entry.Next;
        let wanted_type = matches!(entry.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211);
        if !wanted_type
            || entry.OperStatus != IfOperStatusUp
            || entry.FirstGatewayAddress.is_null()
        {
            continue;
        }

        let mut in_use = Vec::new();
        let mut server = entry.FirstDnsServerAddress.cast_const();
        // SAFETY: as above.
        while let Some(current) = unsafe { server.as_ref() } {
            in_use.extend(unsafe { ip_address(&current.Address) }.filter(|ip| !is_placeholder(ip)));
            server = current.Next;
        }

        // SAFETY: as above; both strings are null-terminated.
        let (name, guid) = unsafe {
            (
                entry.FriendlyName.to_string().unwrap_or_default(),
                entry.AdapterName.to_string().unwrap_or_default(),
            )
        };
        adapters.push(Adapter {
            name,
            // SAFETY: every variant of this union is plain integers.
            v4_index: unsafe { entry.Anonymous1.Anonymous.IfIndex },
            v6_index: entry.Ipv6IfIndex,
            physical: is_physical(entry),
            fixed_v4: fixed_servers("Tcpip", &guid),
            fixed_v6: fixed_servers("Tcpip6", &guid),
            in_use,
        });
    }
    adapters
}

fn is_physical(entry: &IP_ADAPTER_ADDRESSES_LH) -> bool {
    const HARDWARE_INTERFACE: u8 = 1;
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: entry.Luid,
        ..Default::default()
    };
    // SAFETY: `row` is valid and identifies the interface by its LUID.
    let result = unsafe { GetIfEntry2(&mut row) };
    result.is_ok() && row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0
}

/// The servers set by hand for an adapter, which Windows keeps in the registry.
fn fixed_servers(service: &str, guid: &str) -> Vec<IpAddr> {
    let path =
        format!(r"SYSTEM\CurrentControlSet\Services\{service}\Parameters\Interfaces\{guid}");
    open_hklm(&path)
        .and_then(|key| key.get_value::<String, _>("NameServer").ok())
        .map(|list| parse_servers(&list))
        .unwrap_or_default()
}

fn parse_servers(list: &str) -> Vec<IpAddr> {
    list.split([',', ' '])
        .filter_map(|ip| ip.parse().ok())
        .collect()
}

/// # Safety
/// The address must point to a valid socket address for its family, or be null.
unsafe fn ip_address(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    // SAFETY: guaranteed by the caller; the family says which structure it is.
    unsafe {
        match address.lpSockaddr.as_ref()?.sa_family {
            AF_INET => {
                let v4 = &*address.lpSockaddr.cast::<SOCKADDR_IN>();
                Some(Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes()).into())
            }
            AF_INET6 => {
                let v6 = &*address.lpSockaddr.cast::<SOCKADDR_IN6>();
                Some(Ipv6Addr::from(v6.sin6_addr.u.Byte).into())
            }
            _ => None,
        }
    }
}

/// Windows lists fec0:0:0:ffff::1 to ::3 when there is no real IPv6 server.
fn is_placeholder(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v6) if v6.segments()[..4] == [0xfec0, 0, 0, 0xffff])
}

fn join(servers: &[IpAddr]) -> String {
    let servers: Vec<String> = servers.iter().map(IpAddr::to_string).collect();
    servers.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(fixed_v4: &str, fixed_v6: &str, in_use: &str) -> Adapter {
        Adapter {
            name: "Test".into(),
            v4_index: 7,
            v6_index: 7,
            physical: true,
            fixed_v4: parse_servers(fixed_v4),
            fixed_v6: parse_servers(fixed_v6),
            in_use: parse_servers(in_use),
        }
    }

    #[test]
    fn recognises_the_current_choice() {
        let choice = |a| current_choice(&[a]);
        assert_eq!(choice(adapter("", "", "192.168.1.1")), Some(DnsChoice::Automatic));
        assert_eq!(
            choice(adapter("1.1.1.1,1.0.0.1", "2606:4700:4700::1111,2606:4700:4700::1001", "")),
            Some(DnsChoice::Cloudflare)
        );
        assert_eq!(
            choice(adapter("8.8.8.8 8.8.4.4", "", "8.8.8.8,8.8.4.4")),
            Some(DnsChoice::Google)
        );
        // The router's IPv6 server would still be used.
        assert_eq!(choice(adapter("8.8.8.8,8.8.4.4", "", "8.8.8.8,2001:db8::1")), None);
        assert_eq!(choice(adapter("10.0.0.53", "", "10.0.0.53")), None);
    }

    #[test]
    fn builds_the_netsh_commands() {
        let lines = |v4, v6, choice| -> Vec<String> {
            netsh_commands(v4, v6, choice).iter().map(|c| c.join(" ")).collect()
        };
        assert_eq!(
            lines(11, 12, DnsChoice::Quad9),
            [
                "interface ipv4 set dnsservers name=11 source=static address=9.9.9.9 validate=no",
                "interface ipv4 add dnsservers name=11 address=149.112.112.112 index=2 validate=no",
                "interface ipv6 set dnsservers name=12 source=static address=2620:fe::fe validate=no",
                "interface ipv6 add dnsservers name=12 address=2620:fe::9 index=2 validate=no",
            ]
        );
        assert_eq!(
            lines(11, 0, DnsChoice::Automatic),
            ["interface ipv4 set dnsservers name=11 source=dhcp"]
        );
    }

    #[test]
    fn reads_this_computer() {
        // Shown with `cargo test -- --nocapture`, to compare with Windows.
        for a in active_adapters() {
            println!("ADAPTER {} {} {} {:?}", a.name, a.v4_index, a.v6_index, a.in_use);
        }
        if let Some(status) = DnsStatus::read() {
            println!("DNS {}", status.describe());
        }
    }
}
