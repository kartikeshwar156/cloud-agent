use std::io::Read;

use anyhow::{Context, Result};

/// `my-App.v2` -> `app_my_app_v2`: safe to use unquoted as a SQL identifier.
pub fn sql_ident(project: &str) -> String {
    let cleaned: String = project
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(50)
        .collect();
    format!("app_{cleaned}")
}

/// Random lowercase hex string from the kernel's CSPRNG.
pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .context("reading /dev/urandom")?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ident_is_sql_safe() {
        assert_eq!(sql_ident("my-App.v2"), "app_my_app_v2");
        assert_eq!(random_hex(16).unwrap().len(), 32);
    }
}
