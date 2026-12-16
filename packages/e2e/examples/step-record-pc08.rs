// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Only ingest the verified, unmarked PC-08 ballot body. Never publish the full page or XML.
use anyhow::{ensure, Context, Result};
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::json;
use std::{env, fs, io::Read, os::unix::fs::MetadataExt, path::Path};

const CASE: &str = "PC-08 At most two, confirm unfilled, confirmation on, audit in help, alphabetical: only the unfilled positions dialog";
const KEYWORD: &str = "the unmarked council ballot is captured for the explorer";
const SCREEN: &str = "browser/explorer-pc08/ballot-screen.png";
/// The capture's name in the recorded run.
const CAPTURE: &str = "ballot-screen.png";
const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

fn passed(node: Node<'_, '_>) -> bool {
    let mut statuses = node.children().filter(|n| n.has_tag_name("status"));
    statuses.next().and_then(|n| n.attribute("status")) == Some("PASS") && statuses.next().is_none()
}

fn approved(xml: &str) -> Result<bool> {
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
        },
    )
    .map_err(|_| anyhow::anyhow!("Invalid Robot output"))?;
    let mut cases = doc
        .descendants()
        .filter(|n| {
            n.has_tag_name("suite")
                && Path::new(n.attribute("source").unwrap_or_default())
                    .ends_with("portal/cast-dialogs.robot")
        })
        .flat_map(|suite| suite.children())
        .filter(|n| n.has_tag_name("test") && n.attribute("name") == Some(CASE));
    let Some(test) = cases.next() else {
        return Ok(false);
    };
    ensure!(cases.next().is_none(), "Duplicate PC-08 result");
    let eligible = test.children().any(|n| {
        let name = n
            .attribute("source_name")
            .or_else(|| n.attribute("name"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        n.has_tag_name("kw")
            && n.attribute("owner") == Some("PortalVoter")
            && name.strip_prefix("and ").unwrap_or(&name) == KEYWORD
            && passed(n)
    });
    Ok(passed(test) && eligible)
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let valid = || path.canonicalize().is_ok_and(|p| p == path) && path.is_file();
    ensure!(valid(), "Invalid evidence path");
    let file = fs::File::open(path)?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.nlink() == 1 && info.len() <= limit && valid(),
        "Invalid evidence file"
    );
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 == info.len(),
        "Evidence changed while reading"
    );
    Ok(data)
}

fn valid_png(data: &[u8]) -> bool {
    let word = |bytes: &[u8]| u32::from_be_bytes(bytes[..4].try_into().unwrap());
    let Some(mut rest) = data.strip_prefix(MAGIC) else {
        return false;
    };
    let mut first = true;
    let mut seen_data = false;
    while rest.len() >= 12 {
        let len = word(rest) as usize;
        if len > rest.len() - 12 || crc32fast::hash(&rest[4..8 + len]) != word(&rest[8 + len..]) {
            return false;
        }
        match &rest[4..8] {
            b"IHDR" if first && len == 13 => {
                if !(120..=1280).contains(&word(&rest[8..]))
                    || !(180..900).contains(&word(&rest[12..]))
                {
                    return false;
                }
            }
            b"IDAT" if !first && len > 0 => seen_data = true,
            b"IEND" => return len == 0 && seen_data && rest.len() == 12,
            _ => return false,
        }
        first = false;
        rest = &rest[12 + len..];
    }
    false
}

fn record(root: &Path, out: &Path, sha: &str) -> Result<bool> {
    ensure!(
        sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit()),
        "Expected an exact build SHA"
    );
    let root = root.canonicalize()?;
    let result = root.join("output.xml");
    if !result.try_exists()? {
        return Ok(false);
    }
    let xml = read(&result, 32 * 1024 * 1024)?;
    if !approved(std::str::from_utf8(&xml)?)? {
        return Ok(false);
    }
    let image = read(&root.join(SCREEN), 2 * 1024 * 1024)?;
    ensure!(
        valid_png(&image),
        "Invalid or unsupported PC-08 ballot capture"
    );
    let manifest = json!({
        "schemaVersion":1, "caseId":"pc08-voting-portal-ballot",
        "title":"PC-08: City council ballot and confirmation", "status":"passed", "buildSha":sha,
        "steps":[
            {"title":"Verify the published two-selection ballot","status":"passed"},
            {"title":"Open the ballot in the Voting Portal and check the unmarked candidate list","status":"passed"},
            {"title":"Check the unfilled positions dialog and tally the cast ballot once","status":"passed"}
        ],
        "artifacts":[{"label":"Actual browser capture","path":CAPTURE,"kind":"png"}]
    });
    fs::create_dir(out)?;
    fs::write(out.join(CAPTURE), image)?;
    fs::write(out.join("run.json"), serde_json::to_vec(&manifest)?)?;
    Ok(true)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [root, out, sha] = args.as_slice() else {
        anyhow::bail!("Usage: step-record-pc08 BROWSER_DIR NEW_CASE_DIR BUILD_SHA")
    };
    if record(
        Path::new(root),
        Path::new(out),
        sha.to_str().context("Invalid SHA")?,
    )? {
        println!("Recorded PC-08 ballot capture");
    } else {
        println!("No passed PC-08 ballot capture");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn report() -> String {
        format!(
            r#"<robot><suite source="/path/portal/cast-dialogs.robot"><test name="{CASE}"><kw name="And {KEYWORD}" owner="PortalVoter"><arg>private-request</arg><status status="PASS"/></kw><status status="PASS"/></test></suite></robot>"#
        )
    }
    fn chunk(png: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(data);
        png.extend(crc32fast::hash(&png[start..]).to_be_bytes());
    }
    fn png(height: u32, metadata: bool) -> Vec<u8> {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let mut data = MAGIC.to_vec();
        let mut header = 120u32.to_be_bytes().to_vec();
        header.extend(height.to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        chunk(&mut data, b"IHDR", &header);
        if metadata {
            chunk(&mut data, b"tEXt", b"private")
        }
        let mut z = ZlibEncoder::new(vec![], Compression::fast());
        z.write_all(&vec![0; 361 * height as usize]).unwrap();
        chunk(&mut data, b"IDAT", &z.finish().unwrap());
        chunk(&mut data, b"IEND", &[]);
        data
    }
    #[test]
    fn requires_exact_passing_case_and_keyword() {
        let xml = report();
        assert!(approved(&xml).unwrap());
        assert!(approved(&xml.replace("kw name=", "kw source_name=")).unwrap());
        for other in [
            xml.replace(CASE, "another"),
            xml.replace("portal/", "other/"),
            xml.replace(KEYWORD, "older full screen"),
            xml.replace("PortalVoter", "other"),
            xml.replacen("PASS", "FAIL", 1),
            xml.replace(
                "</kw><status status=\"PASS\"",
                "</kw><status status=\"FAIL\"",
            ),
        ] {
            assert!(!approved(&other).unwrap())
        }
        assert!(approved(&format!("<run>{xml}{xml}</run>")).is_err());
        assert!(approved("<robot>").is_err());
    }
    #[test]
    fn rejects_metadata_corruption_and_viewport_capture() {
        let mut data = png(180, false);
        assert!(valid_png(&data));
        assert!(!valid_png(&png(900, false)));
        assert!(!valid_png(&png(180, true)));
        assert!(!valid_png(&data[..data.len() - 1]));
        data.push(1);
        assert!(!valid_png(&data));
        data.pop();
        data[11] ^= 1;
        assert!(!valid_png(&data));
    }
    #[test]
    fn records_only_the_verified_body_and_rejects_links() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let out = root.join("case");
        let sha = "a".repeat(40);
        assert!(!record(root, &out, &sha)?);
        fs::write(root.join("output.xml"), report())?;
        let path = root.join(SCREEN);
        fs::create_dir_all(path.parent().unwrap())?;
        let original = root.join("original");
        fs::write(&original, png(180, false))?;
        symlink(&original, &path)?;
        assert!(record(root, &out, &sha).is_err());
        fs::remove_file(&path)?;
        fs::hard_link(&original, &path)?;
        assert!(record(root, &out, &sha).is_err());
        fs::remove_file(&original)?;
        assert!(record(root, &out, "bad").is_err());
        assert!(record(root, &out, &sha)?);
        let manifest = fs::read_to_string(out.join("run.json"))?;
        assert!(!manifest.contains("private-request"));
        let row: serde_json::Value = serde_json::from_str(&manifest)?;
        assert_eq!(row["caseId"], "pc08-voting-portal-ballot");
        assert_eq!(
            row["artifacts"],
            json!([{"label":"Actual browser capture","path":"ballot-screen.png","kind":"png"}])
        );
        assert_eq!(fs::read(out.join("ballot-screen.png"))?, fs::read(path)?);
        assert!(record(root, &out, &sha).is_err());
        Ok(())
    }
}
