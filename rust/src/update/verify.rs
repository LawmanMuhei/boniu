use super::{Result, Version, MAX_EXE};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    ptr,
};
use windows::{
    core::{w, Owned, HSTRING},
    Win32::{
        Security::Cryptography::*,
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
        },
    },
};

const INVALID: &str = "校验文件格式错误";
const HASH_ERROR: &str = "计算 SHA-256 失败";
const WRONG_EXE: &str = "更新程序架构、产品或版本不符";

pub(super) fn checksum(bytes: &[u8]) -> Result<String> {
    let body = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let first = body
        .trim_start_matches('\u{feff}')
        .split_ascii_whitespace()
        .next()
        .ok_or(INVALID)?;
    if first.len() != 64 || !first.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    Ok(first.to_ascii_lowercase())
}

pub(super) fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|_| HASH_ERROR)?;
    if file.metadata().map_err(|_| HASH_ERROR)?.len() > MAX_EXE as u64 {
        return Err(HASH_ERROR);
    }
    let mut handle = BCRYPT_HASH_HANDLE::default();
    let hash = unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, None, None, 0)
            .ok()
            .map_err(|_| HASH_ERROR)?;
        Owned::new(handle)
    };
    let mut buffer = [0u8; 32768];
    loop {
        let n = file.read(&mut buffer).map_err(|_| HASH_ERROR)?;
        if n == 0 {
            break;
        }
        unsafe { BCryptHashData(*hash, &buffer[..n], 0) }
            .ok()
            .map_err(|_| HASH_ERROR)?;
    }
    let mut digest = [0u8; 32];
    unsafe { BCryptFinishHash(*hash, &mut digest, 0) }
        .ok()
        .map_err(|_| HASH_ERROR)?;
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(super) fn executable(path: &Path, version: Version, expected: &str) -> Result<()> {
    if sha256(path)? != expected {
        return Err("SHA-256 校验失败，已取消更新");
    }
    if !machine_matches(path).unwrap_or(false) || !metadata_matches(path, version) {
        return Err(WRONG_EXE);
    }
    Ok(())
}

fn machine_matches(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)?;
    let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe)?;
    let machine = if cfg!(target_arch = "x86") {
        0x014c
    } else {
        0x8664
    };
    Ok(&header[..2] == b"MZ"
        && &pe[..4] == b"PE\0\0"
        && u16::from_le_bytes([pe[4], pe[5]]) == machine)
}

fn metadata_matches(path: &Path, version: Version) -> bool {
    let name = HSTRING::from(path.as_os_str());
    unsafe {
        let length = GetFileVersionInfoSizeW(&name, None);
        if length == 0 || length > 1024 * 1024 {
            return false;
        }
        let mut data = vec![0u32; length.div_ceil(4) as usize];
        let block = data.as_mut_ptr().cast();
        if GetFileVersionInfoW(&name, None, length, block).is_err() {
            return false;
        }
        let mut pointer = ptr::null_mut();
        let mut size = 0;
        if !VerQueryValueW(block, w!("\\"), &mut pointer, &mut size).as_bool()
            || pointer.is_null()
            || size < size_of::<VS_FIXEDFILEINFO>() as u32
        {
            return false;
        }
        let info = pointer.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        if info.dwSignature != 0xfeef04bd
            || info.dwFileVersionMS != (u32::from(version.0) << 16 | u32::from(version.1))
            || info.dwFileVersionLS != u32::from(version.2) << 16
        {
            return false;
        }
        if !VerQueryValueW(
            block,
            w!("\\StringFileInfo\\040904B0\\ProductName"),
            &mut pointer,
            &mut size,
        )
        .as_bool()
            || pointer.is_null()
            || size != 13
        {
            return false;
        }
        let product = std::slice::from_raw_parts(pointer.cast::<u16>(), size as usize);
        product.iter().copied().eq("Boniu Native\0".encode_utf16())
    }
}
