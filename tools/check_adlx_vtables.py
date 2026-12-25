#!/usr/bin/env python3
"""Checks the ADLX function tables in src/sys/adlx.rs against AMD's C headers, slot by slot.

    python3 tools/check_adlx_vtables.py <ADLX SDK>/SDK/Include

A slot out of place would make Cinder call the wrong driver function, so run this after editing a table.
"""
import pathlib, re, sys

RUST = {  # Rust table -> ADLX interface
    "Base": "IADLXInterface", "SystemVtbl": "IADLXSystem", "GpuListVtbl": "IADLXGPUList", "GpuVtbl": "IADLXGPU",
    "ServicesVtbl": "IADLXGPUTuningServices", "Gfx2Vtbl": "IADLXManualGraphicsTuning2",
    "Vram2Vtbl": "IADLXManualVRAMTuning2", "PowerVtbl": "IADLXManualPowerTuning", "FanVtbl": "IADLXManualFanTuning",
    "FanStatesVtbl": "IADLXManualFanTuningStateList", "FanStateVtbl": "IADLXManualFanTuningState",
    # the Display page's FreeSync read (IDisplays.h, IDisplaySettings.h, where AMD names the table IADLXFreeSyncVtbl)
    "DisplayServicesVtbl": "IADLXDisplayServices", "DisplayListVtbl": "IADLXDisplayList", "DisplayVtbl": "IADLXDisplay",
    "FreeSyncVtbl": "IADLXFreeSync",
}

def c_tables(include):
    out = {}
    for f in pathlib.Path(include).glob("*.h"):
        for m in re.finditer(r"typedef struct (IADLX\w*?)Vtbl\s*\{(.*?)\}\s*\1Vtbl;", f.read_text(errors="replace"), re.S):
            out[m.group(1)] = re.findall(r"\(\s*ADLX_STD_CALL\s*\*\s*(\w+)\s*\)", m.group(2))
    return out

def rust_tables(src):
    out = {}
    for m in re.finditer(r"struct (\w+)\s*\{(.*?)\n\}", src, re.S):
        if m.group(1) not in RUST:
            continue
        slots = []
        for name in re.findall(r"^\s*(\w+)\s*:", m.group(2), re.M):
            slots += ["Acquire", "Release", "QueryInterface"] if name == "b" else [name]
        out[m.group(1)] = slots
    return out

def main():
    c = c_tables(sys.argv[1])
    rust = rust_tables((pathlib.Path(__file__).parent.parent / "src/sys/adlx.rs").read_text())
    bad = 0
    for r, iface in RUST.items():
        mine, theirs = rust.get(r), c.get(iface)
        if mine is None or theirs is None:
            print(f"MISSING {r} / {iface}")
            bad += 1
        elif theirs[: len(mine)] != mine:
            print(f"MISMATCH {r} vs {iface}:\n  rust {mine}\n  C    {theirs[:len(mine)]}")
            bad += 1
        else:
            print(f"ok {r}: {len(mine)} slots match {iface}")
    sys.exit(1 if bad else 0)

main()
