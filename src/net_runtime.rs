// Shared by the VM and generated native programs.
pub fn http_get(url: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::process::Command;
    use std::time::Duration;

    if url.starts_with("https://") || url.starts_with("HTTPS://") {
        let output = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "10",
                "--max-filesize",
                "16777216",
                url,
            ])
            .output()
            .map_err(|e| format!("HTTPS request failed to start: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("HTTPS request failed: {}", output.status)
            } else {
                format!("HTTPS request failed: {err}")
            });
        }
        if output.stdout.len() > 16 * 1024 * 1024 {
            return Err("HTTP response exceeds the size limit".into());
        }
        return String::from_utf8(output.stdout).map_err(|e| e.to_string());
    }

    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("HTTP://"))
        .ok_or("Only http:// and https:// are supported")?;
    if rest.bytes().any(|b| b <= b' ' || b == 127 || b == b'#') {
        return Err("Invalid HTTP address".into());
    }
    let (authority, path) = match rest.split_once('/') {
        Some((host, path)) => (host, format!("/{}", path)),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains(['@', '?', '[', ']']) {
        return Err("Invalid HTTP host".into());
    }
    let address = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{}:80", authority)
    };
    let mut stream = TcpStream::connect(address).map_err(|e| e.to_string())?;
    let timeout = Some(Duration::from_secs(10));
    stream
        .set_read_timeout(timeout)
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(timeout)
        .map_err(|e| e.to_string())?;
    write!(
        stream,
        "GET {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        path, authority
    )
    .map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    stream
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut response)
        .map_err(|e| e.to_string())?;
    if response.len() > 16 * 1024 * 1024 {
        return Err("HTTP response exceeds the size limit".into());
    }
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Invalid HTTP response")?;
    let headers = std::str::from_utf8(&response[..split]).map_err(|e| e.to_string())?;
    let status: u16 = headers
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or("Invalid HTTP status")?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP status {}", status));
    }
    if headers
        .lines()
        .skip(1)
        .any(|line| line.to_ascii_lowercase().starts_with("transfer-encoding:"))
    {
        return Err("HTTP transfer encoding is unsupported".into());
    }
    String::from_utf8(response[split + 4..].to_vec()).map_err(|e| e.to_string())
}
