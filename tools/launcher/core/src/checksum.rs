//! Checksums of what is downloaded. Every download is checked against one before anything opens, unpacks or runs it;
//! a mismatch is an error and the file goes (kept, a resumed or repeated download would take it for the whole one). It
//! is never a warning. New downloads: tests/ci/arch-rules.toml, rule "download".
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Sha1,
    Sha256,
    Sha512,
}

/// What a file's bytes must hash to
#[derive(Debug, Clone, PartialEq)]
pub struct Sum {
    kind: Kind,
    hex: String,
}

impl Sum {
    fn new(kind: Kind, hex: &str) -> Result<Sum> {
        let (hex, len) = (hex.trim().to_ascii_lowercase(), match kind {
            Kind::Sha1 => 40,
            Kind::Sha256 => 64,
            Kind::Sha512 => 128,
        });
        ensure!(hex.len() == len && hex.bytes().all(|c| c.is_ascii_hexdigit()), "{hex:?} is not a {kind:?} checksum");
        Ok(Sum { kind, hex })
    }

    pub fn sha1(hex: &str) -> Result<Sum> {
        Sum::new(Kind::Sha1, hex)
    }

    pub fn sha256(hex: &str) -> Result<Sum> {
        Sum::new(Kind::Sha256, hex)
    }

    pub fn sha512(hex: &str) -> Result<Sum> {
        Sum::new(Kind::Sha512, hex)
    }

    /// Apple's measurement of a MobileAsset: of the whole archive as downloaded, still encrypted (compared on iOS 27.2
    /// 24B8117, #1152). The SHA-256 where Apple gives one, else `_Measurement`; an asset with neither is refused.
    pub fn of_asset(a: &serde_json::Value) -> Result<Sum> {
        use base64::Engine;
        let hex = |v: &serde_json::Value| -> Result<String> {
            let b = v.as_str().context("Apple's measurement of the download is not text")?;
            Ok(crate::hex(&base64::engine::general_purpose::STANDARD.decode(b).context("Apple's measurement of the download is not base64")?))
        };
        if !a["_Measurement-SHA256"].is_null() {
            return Sum::sha256(&hex(&a["_Measurement-SHA256"])?);
        }
        match a["_MeasurementAlgorithm"].as_str() {
            Some("SHA-1") => Sum::sha1(&hex(&a["_Measurement"])?),
            Some("SHA-256") => Sum::sha256(&hex(&a["_Measurement"])?),
            alg => bail!("Apple gives no checksum x86Sim knows for this download (algorithm {alg:?}): not used unchecked"),
        }
    }

    /// Whether these bytes are what it is the checksum of
    pub fn is_of(&self, b: &[u8]) -> Result<bool> {
        Ok(self.hash(b)? == self.hex)
    }

    fn hash(&self, r: impl std::io::Read) -> Result<String> {
        match self.kind {
            Kind::Sha1 => hash::<sha1::Sha1>(r),
            Kind::Sha256 => hash::<sha2::Sha256>(r),
            Kind::Sha512 => hash::<sha2::Sha512>(r),
        }
    }

    /// Checks the downloaded file `p`; one that does not match is removed
    pub fn check(&self, p: &Path) -> Result<()> {
        let got = std::fs::File::open(p).map_err(Into::into).and_then(|f| self.hash(f)).with_context(|| p.display().to_string())?;
        if got != self.hex {
            std::fs::remove_file(p).with_context(|| format!("removing {}, whose checksum is wrong", p.display()))?;
            bail!("{}: checksum mismatch, the download is not the file it should be ({:?} {got}, expected {}); removed", p.display(), self.kind, self.hex);
        }
        Ok(())
    }
}

fn hash<D: sha2::Digest>(mut f: impl std::io::Read) -> Result<String> {
    let (mut h, mut buf) = (D::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(crate::hex(&h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // of b"abc"
    const SHA1: &str = "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=";
    const SHA256: &str = "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=";

    #[test]
    fn apples_measurement_prefers_sha256_and_is_never_optional() {
        let both = Sum::of_asset(&json!({"_MeasurementAlgorithm": "SHA-1", "_Measurement": SHA1, "_Measurement-SHA256": SHA256})).unwrap();
        assert_eq!(both, Sum::sha256("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap());
        let old = Sum::of_asset(&json!({"_MeasurementAlgorithm": "SHA-1", "_Measurement": SHA1})).unwrap();
        assert_eq!(old, Sum::sha1("a9993e364706816aba3e25717850c26c9cd0d89d").unwrap());
        for bad in [
            json!({}),
            json!({"_MeasurementAlgorithm": "SHA-1"}),
            json!({"_MeasurementAlgorithm": "MD5", "_Measurement": SHA1}),
            json!({"_MeasurementAlgorithm": "SHA-1", "_Measurement": ""}),
            // a broken SHA-256 is not passed over for the SHA-1
            json!({"_MeasurementAlgorithm": "SHA-1", "_Measurement": SHA1, "_Measurement-SHA256": SHA1}),
        ] {
            assert!(Sum::of_asset(&bad).is_err(), "{bad}");
        }
    }
}
