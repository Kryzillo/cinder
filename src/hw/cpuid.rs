//! Which processor this is, from CPUID: needs no driver and no rights.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Amd,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuId {
    pub vendor: Vendor,
    /// Family and model as Linux counts them (the extended fields folded in): an i7-12700K is 6 / 0x97, a Ryzen 5
    /// 5600X 0x19 / 0x21.
    pub family: u32,
    pub model: u32,
    /// The name the processor gives itself, as it gives it (AMD's temperature offsets go by it).
    pub brand: String,
    /// Leaf 6's EAX: bit 0 a temperature sensor in each core, bit 6 one for the package (Intel).
    pub thermal: u32,
    /// AMD: the processor has energy counters (leaf 0x80000007 EDX bit 14).
    pub amd_energy: bool,
}

/// Family and model from leaf 1's EAX.
pub fn family_model(eax: u32) -> (u32, u32) {
    let (base_family, base_model) = ((eax >> 8) & 0xf, (eax >> 4) & 0xf);
    let family = if base_family == 0xf { base_family + ((eax >> 20) & 0xff) } else { base_family };
    let model = if family >= 6 { base_model | ((eax >> 16) & 0xf) << 4 } else { base_model };
    (family, model)
}

/// This PC's processor. `Vendor::Other` with nothing else on a machine that isn't x86-64.
pub fn this_pc() -> CpuId {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        // SAFETY: CPUID exists on every x86-64 processor; leaves above the highest one are checked before they're asked.
        // (Newer Rust has `__cpuid` safe to call and warns that the block isn't needed; older Rust needs it. Both build this.)
        #[allow(unused_unsafe)]
        let leaf = |n: u32| unsafe { __cpuid(n) };
        let l0 = leaf(0);
        let name: Vec<u8> = [l0.ebx, l0.edx, l0.ecx].iter().flat_map(|r| r.to_le_bytes()).collect();
        let vendor = match name.as_slice() {
            b"GenuineIntel" => Vendor::Intel,
            b"AuthenticAMD" => Vendor::Amd,
            _ => Vendor::Other,
        };
        let (family, model) = family_model(leaf(1).eax);
        let ext = leaf(0x8000_0000).eax;
        let brand = if ext >= 0x8000_0004 {
            let bytes: Vec<u8> = (0x8000_0002..=0x8000_0004u32).flat_map(|n| { let r = leaf(n); [r.eax, r.ebx, r.ecx, r.edx] }).flat_map(|r| r.to_le_bytes()).take_while(|b| *b != 0).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            String::new()
        };
        CpuId {
            vendor,
            family,
            model,
            brand,
            thermal: if l0.eax >= 6 { leaf(6).eax } else { 0 },
            amd_energy: vendor == Vendor::Amd && ext >= 0x8000_0007 && leaf(0x8000_0007).edx >> 14 & 1 == 1,
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        CpuId::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_and_model_fold_in_the_extended_fields() {
        assert_eq!(family_model(0x0009_0672), (6, 0x97)); // Core i7-12700K
        assert_eq!(family_model(0x00a2_0f10), (0x19, 0x21)); // Ryzen 5 5600X
        assert_eq!(family_model(0x00b4_0f40), (0x1a, 0x44)); // Ryzen 7 9800X3D
        assert_eq!(family_model(0x0000_0f41), (0xf, 0x04)); // an old family-15 part: extended model counts there too
    }
}
