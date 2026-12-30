//! System information shown at the top of the window.

use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
use winreg::RegKey;

use crate::dns::DnsStatus;
use crate::hardware::{self, Gpu, Tpm};

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const FIREWALL_POLICY: &str =
    r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy";

pub struct SystemInfo {
    pub computer_name: String,
    pub user_name: String,
    /// The model, e.g. "AMD Ryzen 5 5600X 6-Core Processor".
    pub processor: String,
    pub cores: String,
    pub windows: String,
    pub bitness: &'static str,
    pub product_key: Option<String>,
    /// (profile name, enabled) for the Domain, Private and Public profiles.
    pub firewall: Option<Vec<(&'static str, bool)>>,
    pub is_admin: bool,
    pub gpus: Vec<Gpu>,
    pub tpm: Tpm,
    pub dns: Option<DnsStatus>,
}

impl SystemInfo {
    /// Can take a moment, so call it on a worker thread.
    pub fn collect() -> Self {
        let current_version = open_hklm(CURRENT_VERSION);
        Self {
            computer_name: env("COMPUTERNAME"),
            user_name: env("USERNAME"),
            processor: processor_name().unwrap_or_else(|| env("PROCESSOR_ARCHITECTURE")),
            cores: env("NUMBER_OF_PROCESSORS"),
            windows: current_version
                .as_ref()
                .and_then(windows_caption)
                .unwrap_or_else(|| "Unknown Windows version".into()),
            bitness: if is_64bit_os() { "64-bit" } else { "32-bit" },
            product_key: current_version.as_ref().and_then(|key| {
                let value = key.get_raw_value("DigitalProductId").ok()?;
                decode_product_key(&value.bytes)
            }),
            firewall: firewall_profiles(),
            is_admin: is_admin(),
            gpus: hardware::gpus(),
            tpm: hardware::tpm(),
            dns: DnsStatus::read(),
        }
    }
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "?".into())
}

/// Opens a key under HKLM in the 64-bit registry view.
pub(crate) fn open_hklm(path: &str) -> Option<RegKey> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
        .ok()
}

/// "Microsoft Windows 11 Pro (25H2, build 26100)".
///
/// `ProductName` still says "Windows 10" on Windows 11, so the build number
/// (22000 and later is Windows 11) decides which one it is.
fn windows_caption(key: &RegKey) -> Option<String> {
    let product: String = key.get_value("ProductName").ok()?;
    let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();
    let product = if build.parse::<u32>().unwrap_or(0) >= 22000 {
        product.replacen("Windows 10", "Windows 11", 1)
    } else {
        product
    };

    let mut details = Vec::new();
    if let Ok(display_version) = key.get_value::<String, _>("DisplayVersion") {
        details.push(display_version);
    }
    if !build.is_empty() {
        details.push(format!("build {build}"));
    }

    let mut caption = format!("Microsoft {product}");
    if !details.is_empty() {
        caption.push_str(&format!(" ({})", details.join(", ")));
    }
    Some(caption)
}

fn processor_name() -> Option<String> {
    let name: String = open_hklm(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")?
        .get_value("ProcessorNameString")
        .ok()?;
    // Some processors pad the name with spaces.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

fn is_64bit_os() -> bool {
    cfg!(target_pointer_width = "64") || std::env::var_os("PROCESSOR_ARCHITEW6432").is_some()
}

fn firewall_profiles() -> Option<Vec<(&'static str, bool)>> {
    let profiles = [
        ("Domain", "DomainProfile"),
        ("Private", "StandardProfile"),
        ("Public", "PublicProfile"),
    ];
    let result: Vec<_> = profiles
        .iter()
        .filter_map(|(name, key)| {
            let key = open_hklm(&format!(r"{FIREWALL_POLICY}\{key}"))?;
            let enabled: u32 = key.get_value("EnableFirewall").ok()?;
            Some((*name, enabled != 0))
        })
        .collect();
    (!result.is_empty()).then_some(result)
}

pub fn is_admin() -> bool {
    // SAFETY: IsUserAnAdmin takes no arguments and only reads the process token.
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Decodes the product key stored in the registry value `DigitalProductId`
/// (the same algorithm as the well-known Windows 8+ VBScript).
pub fn decode_product_key(digital_product_id: &[u8]) -> Option<String> {
    const KEY_OFFSET: usize = 52;
    const CHARS: &[u8; 24] = b"BCDFGHJKMPQRTVWXY2346789";

    let mut key: [u8; 15] = digital_product_id
        .get(KEY_OFFSET..KEY_OFFSET + 15)?
        .try_into()
        .ok()?;

    let is_win8 = (key[14] / 6) & 1;
    key[14] &= 0xF7;

    let mut chars = Vec::with_capacity(26);
    let mut last = 0;
    for _ in 0..25 {
        let mut current: u32 = 0;
        for byte in key.iter_mut().rev() {
            current = current * 256 + u32::from(*byte);
            *byte = (current / 24) as u8;
            current %= 24;
        }
        chars.insert(0, CHARS[current as usize]);
        last = current as usize;
    }

    if is_win8 == 1 {
        // The first character is dropped and an "N" goes after the next `last` characters.
        chars.remove(0);
        chars.insert(last, b'N');
    }

    let chars = String::from_utf8(chars).ok()?;
    let groups: Vec<&str> = (0..5).map(|i| &chars[i * 5..i * 5 + 5]).collect();
    Some(groups.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_digital_product_id_decodes_to_all_b() {
        let data = [0u8; 164];
        assert_eq!(
            decode_product_key(&data).as_deref(),
            Some("BBBBB-BBBBB-BBBBB-BBBBB-BBBBB")
        );
    }

    #[test]
    fn short_data_is_rejected() {
        assert_eq!(decode_product_key(&[0u8; 20]), None);
    }

    #[test]
    fn collect_does_not_panic() {
        let info = SystemInfo::collect();
        assert!(!info.windows.is_empty());
        if std::env::var_os("PRINT_PRODUCT_KEY").is_some() {
            println!("KEY={}", info.product_key.unwrap_or_default());
        }
    }
}
