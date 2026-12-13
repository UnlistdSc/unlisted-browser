//! FFI: replace icon and version resources of a PE file with `UpdateResourceW`.

use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};

use anyhow::Context;
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{
            BeginUpdateResourceW, EndUpdateResourceW, EnumResourceLanguagesW, EnumResourceNamesW,
            LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW, UpdateResourceW,
        },
    },
    core::{BOOL, PCWSTR},
};

use crate::brand::{ResEntry, ResId};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// `MAKEINTRESOURCE` for ids, a NUL-terminated buffer for names (kept alive by `buf`).
fn res_ptr(id: &ResId, buf: &mut Vec<u16>) -> PCWSTR {
    match id {
        ResId::Id(n) => PCWSTR(*n as usize as *const u16),
        ResId::Name(name) => {
            *buf = name.iter().copied().chain([0]).collect();
            PCWSTR(buf.as_ptr())
        }
    }
}

fn to_id(p: PCWSTR) -> ResId {
    let v = p.0 as usize;
    if v <= 0xFFFF {
        ResId::Id(v as u16)
    } else {
        // SAFETY: non-integer resource names passed to enumeration callbacks are valid
        // NUL-terminated strings for the duration of the callback.
        ResId::Name(unsafe { p.as_wide() }.to_vec())
    }
}

unsafe extern "system" fn on_name(_m: HMODULE, _t: PCWSTR, name: PCWSTR, lparam: isize) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<ResId>` passed by `existing` for this enumeration.
    let names = unsafe { &mut *(lparam as *mut Vec<ResId>) };
    names.push(to_id(name));
    true.into()
}

unsafe extern "system" fn on_lang(_m: HMODULE, _t: PCWSTR, _n: PCWSTR, lang: u16, lparam: isize) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<u16>` passed by `existing` for this enumeration.
    let langs = unsafe { &mut *(lparam as *mut Vec<u16>) };
    langs.push(lang);
    true.into()
}

/// (type, name, language) of every icon, icon group and version resource in `exe`.
fn existing(exe: &Path) -> anyhow::Result<Vec<(u16, ResId, u16)>> {
    let path = wide(exe);
    // SAFETY: loads the file as a resource-only data image (no code runs); freed below.
    let module = unsafe {
        LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE)
    }
    .with_context(|| format!("loading {} as data", exe.display()))?;
    let mut out = Vec::new();
    for kind in [RT_ICON, RT_GROUP_ICON, RT_VERSION] {
        let mut names: Vec<ResId> = Vec::new();
        // SAFETY: `module` is valid; the callback only touches `names` through `lparam`,
        // which outlives the call. A FALSE result just means "no resources of this type".
        let _ = unsafe {
            EnumResourceNamesW(
                Some(module),
                PCWSTR(kind as usize as *const u16),
                Some(on_name),
                &mut names as *mut Vec<ResId> as isize,
            )
        };
        for name in names {
            let mut buf = Vec::new();
            let mut langs: Vec<u16> = Vec::new();
            // SAFETY: as above; `buf` keeps a string name alive during the call.
            let _ = unsafe {
                EnumResourceLanguagesW(
                    Some(module),
                    PCWSTR(kind as usize as *const u16),
                    res_ptr(&name, &mut buf),
                    Some(on_lang),
                    &mut langs as *mut Vec<u16> as isize,
                )
            };
            out.extend(langs.into_iter().map(|l| (kind, name.clone(), l)));
        }
    }
    // SAFETY: `module` came from LoadLibraryExW above and is not used afterwards.
    unsafe { FreeLibrary(module) }.ok();
    Ok(out)
}

/// Removes every icon, icon group and version resource of `exe` and writes `new` instead.
pub fn replace_icon_and_version(exe: &Path, new: &[ResEntry]) -> anyhow::Result<()> {
    let old = existing(exe)?;
    let path = wide(exe);
    // SAFETY: `path` is NUL-terminated; the handle is closed by EndUpdateResourceW below.
    let h = unsafe { BeginUpdateResourceW(PCWSTR(path.as_ptr()), false) }
        .with_context(|| format!("BeginUpdateResource {}", exe.display()))?;
    let apply = || -> anyhow::Result<()> {
        for (kind, name, lang) in &old {
            let mut buf = Vec::new();
            // SAFETY: valid update handle; NULL data with size 0 deletes the resource.
            unsafe { UpdateResourceW(h, PCWSTR(*kind as usize as *const u16), res_ptr(name, &mut buf), *lang, None, 0) }
                .context("deleting an old resource")?;
        }
        for e in new {
            let (mut kb, mut nb) = (Vec::new(), Vec::new());
            // SAFETY: valid update handle; `e.data` outlives the call (the API copies it).
            unsafe {
                UpdateResourceW(
                    h,
                    res_ptr(&e.kind, &mut kb),
                    res_ptr(&e.name, &mut nb),
                    e.language,
                    Some(e.data.as_ptr() as *const c_void),
                    e.data.len() as u32,
                )
            }
            .context("writing a resource")?;
        }
        Ok(())
    };
    let result = apply();
    // SAFETY: `h` is the handle from BeginUpdateResourceW; discard the changes on failure.
    unsafe { EndUpdateResourceW(h, result.is_err()) }.context("EndUpdateResource")?;
    result
}
