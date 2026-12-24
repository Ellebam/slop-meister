pub mod api;
pub mod board;
pub mod collect;
pub mod grove;
pub mod ikarus;
pub mod notify;
pub mod receive;

pub const COMMANDS: &[&[slop_core::Command]] = &[
    board::COMMANDS,
    grove::COMMANDS,
    notify::COMMANDS,
    ikarus::COMMANDS,
    collect::COMMANDS,
    receive::COMMANDS,
];

pub struct Asset {
    pub name: &'static str,
    pub digest: &'static str,
    pub raw: &'static [u8],
    pub gzip: &'static [u8],
}

pub static WEB: &[Asset] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

#[test]
fn web_assets_are_self_contained() {
    use slop_core::api::hex;
    use std::io::Read;
    let module = WEB
        .iter()
        .find(|a| a.name == "ikarus/ui-state.mjs")
        .unwrap();
    assert!(
        std::str::from_utf8(module.raw)
            .unwrap()
            .contains("sanitizeUiState")
    );
    for asset in WEB {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(asset.gzip)
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, asset.raw);
        assert_eq!(asset.digest, hex::sha256(asset.raw));
    }
}

#[cfg(test)]
#[test]
fn the_board_policy_names_the_style_and_the_script_of_its_page() {
    use base64::prelude::*;
    use sha2::{Digest, Sha256};
    let read = |name| {
        let asset = WEB.iter().find(|a| a.name == name).unwrap();
        std::str::from_utf8(asset.raw).unwrap()
    };
    let (page, policy) = (read("board/index.html"), read("board/policy.txt"));
    for tag in ["style", "script"] {
        let (_, rest) = page.split_once(&format!("<{tag}>")).unwrap();
        let (inline, _) = rest.split_once(&format!("</{tag}>")).unwrap();
        let sum = BASE64_STANDARD.encode(Sha256::digest(inline));
        assert!(policy.contains(&format!("'sha256-{sum}'")), "{tag}: {sum}");
    }
}
