//! Hardware information: memory, graphics cards and TPM.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::TpmBaseServices::{
    Tbsi_GetDeviceInfo, TPM_DEVICE_INFO, TPM_VERSION_12, TPM_VERSION_20,
};

const TBS_SUCCESS: u32 = 0;
const TBS_E_TPM_NOT_FOUND: u32 = 0x8028_400F;

pub struct Memory {
    pub total: u64,
    pub available: u64,
}

pub struct Gpu {
    pub name: String,
    pub dedicated_memory: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tpm {
    V20,
    V12,
    NotFound,
    Unknown,
}

impl Tpm {
    pub fn label(self) -> &'static str {
        match self {
            Self::V20 => "Version 2.0",
            Self::V12 => "Version 1.2",
            Self::NotFound => "Not found or disabled",
            Self::Unknown => "Not detected",
        }
    }
}

/// Cheap enough to call on every frame.
pub fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid structure with its length filled in.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

/// The graphics cards present now, without the software renderer.
///
/// Virtual displays (Parsec, for example) make DXGI list the real card again
/// under another LUID, so each model appears once, even if two are installed.
pub fn gpus() -> Vec<Gpu> {
    let mut gpus = Vec::new();
    // SAFETY: plain DXGI calls; the returned interfaces are reference counted.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return gpus;
        };
        let mut seen = Vec::new();
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            let model = (desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision);
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || seen.contains(&model) {
                continue;
            }
            seen.push(model);
            gpus.push(Gpu {
                name: from_wide(&desc.Description),
                dedicated_memory: desc.DedicatedVideoMemory as u64,
            });
        }
    }
    gpus
}

pub fn tpm() -> Tpm {
    let mut info = TPM_DEVICE_INFO::default();
    // SAFETY: the pointer and size describe the same valid structure.
    let result = unsafe {
        Tbsi_GetDeviceInfo(
            size_of::<TPM_DEVICE_INFO>() as u32,
            (&raw mut info).cast(),
        )
    };
    match (result, info.tpmVersion) {
        (TBS_SUCCESS, TPM_VERSION_20) => Tpm::V20,
        (TBS_SUCCESS, TPM_VERSION_12) => Tpm::V12,
        (TBS_E_TPM_NOT_FOUND, _) => Tpm::NotFound,
        _ => Tpm::Unknown,
    }
}

/// "931.5 GB", in the same 1024-based units File Explorer uses.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["MB", "GB", "TB", "PB"];
    let mut value = bytes as f64 / (1024.0 * 1024.0);
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn from_wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end]).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes() {
        assert_eq!(format_bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(format_bytes(8 * 1024 * 1024 * 1024), "8.0 GB");
        assert_eq!(format_bytes(1536 * 1024 * 1024 * 1024), "1.5 TB");
    }

    #[test]
    fn reads_this_computer() {
        let memory = memory().expect("memory");
        assert!(memory.available <= memory.total);

        // Shown with `cargo test -- --nocapture`, to compare with Windows.
        println!("RAM {} {}", memory.total, memory.available);
        for gpu in gpus() {
            println!("GPU {} {}", gpu.name, gpu.dedicated_memory);
        }
        println!("TPM {:?}", tpm());
    }
}
