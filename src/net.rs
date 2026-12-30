//! HTTPS through WinHTTP, which follows the system's proxy and certificate settings.

use std::io::Write;
use windows::Win32::Networking::WinHttp::*;
use windows::core::*;

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn handle(p: *mut core::ffi::c_void) -> Result<Handle> {
    if p.is_null() { Err(Error::from_thread()) } else { Ok(Handle(p)) }
}

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
}

/// `each` receives (chunk, bytes so far, total or 0) and may return false to cancel.
pub fn request(method: &str, url: &str, headers: &str, body: &[u8], mut each: impl FnMut(&[u8], u64, u64) -> bool) -> Result<u32> {
    let secure = url.starts_with("https://");
    let rest = url.split_once("://").map_or(url, |r| r.1);
    let (host, path) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
    let (host, port) = host.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((host, if secure { 443 } else { 80 }));
    unsafe {
        let s = handle(WinHttpOpen(w!("Quire"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 30_000, 60_000)?;
        let c = handle(WinHttpConnect(s.0, &HSTRING::from(host), port, 0))?;
        let r = handle(WinHttpOpenRequest(c.0, &HSTRING::from(method), &HSTRING::from(path), None, None, std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }))?;
        let h: Vec<u16> = headers.encode_utf16().collect();
        WinHttpSendRequest(r.0, (!h.is_empty()).then_some(&h[..]), (!body.is_empty()).then_some(body.as_ptr().cast()), body.len() as u32, body.len() as u32, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let num = |q: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            WinHttpQueryHeaders(r.0, q | WINHTTP_QUERY_FLAG_NUMBER, None, Some((&raw mut v).cast()), &mut n, std::ptr::null_mut()).ok().map(|_| v)
        };
        let status = num(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        let total = num(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as u64;
        let mut buf = vec![0u8; 64 << 10];
        let mut done = 0;
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if !each(&buf[..n as usize], done, total) {
                return Err(Error::from(windows::Win32::Foundation::E_ABORT));
            }
        }
        if total > 0 && done < total {
            return Err(Error::new(windows::Win32::Foundation::E_FAIL, "The connection was lost."));
        }
        Ok(status)
    }
}

pub fn fetch(method: &str, url: &str, headers: &str, body: &[u8]) -> Result<Response> {
    let mut out = Vec::new();
    let status = request(method, url, headers, body, |b, n, _| {
        out.extend_from_slice(b);
        n < 256 << 20
    })?;
    Ok(Response { status, body: out })
}

/// Download to a file and check its SHA-256 before anyone can use it.
pub fn download(url: &str, to: &std::path::Path, sha256: &str, mut progress: impl FnMut(u64, u64) -> bool) -> std::result::Result<(), String> {
    let part = to.with_extension("part");
    let r = (|| {
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new().ok_or("Windows could not verify the download")?;
        let mut io = Ok(());
        let status = request("GET", url, "", &[], |b, n, t| {
            hash.add(b);
            io = f.write_all(b);
            io.is_ok() && progress(n, t)
        });
        io.map_err(|e| format!("the file could not be saved ({e})"))?;
        let status = status.map_err(|e| e.message())?;
        if status != 200 {
            return Err(format!("the server answered {status}"));
        }
        if hash.finish() != sha256 {
            return Err("the file did not arrive intact".into());
        }
        drop(f);
        std::fs::rename(&part, to).map_err(|e| e.to_string())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

pub struct Sha256(windows::Win32::Security::Cryptography::BCRYPT_HASH_HANDLE);

impl Sha256 {
    pub fn new() -> Option<Sha256> {
        use windows::Win32::Security::Cryptography::*;
        let mut h = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0).ok().ok()? };
        Some(Sha256(h))
    }
    pub fn add(&mut self, b: &[u8]) {
        unsafe {
            let _ = windows::Win32::Security::Cryptography::BCryptHashData(self.0, b, 0);
        }
    }
    pub fn finish(self) -> String {
        let mut o = [0u8; 32];
        unsafe {
            let _ = windows::Win32::Security::Cryptography::BCryptFinishHash(self.0, &mut o, 0);
        }
        o.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Security::Cryptography::BCryptDestroyHash(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256() {
        let mut h = super::Sha256::new().unwrap();
        h.add(b"ab");
        h.add(b"c");
        assert_eq!(h.finish(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
