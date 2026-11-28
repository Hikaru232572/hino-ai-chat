use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
fn transform(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    if bytes.len() > 16384 {
        return Err("密钥长度不符合要求。".into());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(if encrypt {
                "Windows 无法加密密钥。"
            } else {
                "Windows 无法解密密钥，请重新录入。"
            }
            .into());
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
pub fn protect(text: &str) -> Result<Vec<u8>, String> {
    transform(text.as_bytes(), true)
}
pub fn unprotect(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(transform(bytes, false)?).map_err(|_| "已保存的密钥无效，请重新录入。".into())
}
