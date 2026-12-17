use super::{
    invalid,
    markdown::{Block, Document},
};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub(super) fn declared(blocks: &[Block], client: &str) -> Vec<Block> {
    let mut active = None;
    let mut nodes = vec![];
    for block in blocks {
        if let Block::Text(line) = block {
            if let Some(name) = line
                .strip_prefix("{{TOOL:")
                .and_then(|v| v.strip_suffix("}}"))
            {
                active = Some(name);
                continue;
            }
            if line == "{{/TOOL}}" {
                active = None;
                continue;
            }
        }
        if active.is_none_or(|name| name == client) {
            nodes.push(block.clone());
        }
    }
    nodes
}

fn normalized(doc: &Document, label: &str) -> Vec<Block> {
    doc.blocks
        .iter()
        .map(|b| match b {
            Block::Heading(n, text) => Block::Heading(*n, text.replace(label, "{{TOOL}}")),
            Block::Text(text) => Block::Text(text.replace(label, "{{TOOL}}")),
            Block::Fence(..) => b.clone(),
        })
        .collect()
}

pub(super) fn check(root: &Path, docs: &BTreeMap<PathBuf, Document>) -> io::Result<()> {
    let base = root.join("dist/claude");
    for (path, doc) in docs {
        let Ok(relative) = path.strip_prefix(&base) else {
            continue;
        };
        let source = docs.get(&root.join("src").join(relative));
        for (client, label) in [
            ("claude", "Claude Code"),
            ("codex", "Codex"),
            ("agy", "agy"),
            ("opencode", "OpenCode"),
        ] {
            let target = root.join("dist").join(client).join(
                if client != "claude" && relative == Path::new("CLAUDE.md") {
                    Path::new("AGENTS.md")
                } else {
                    relative
                },
            );
            let other = docs
                .get(&target)
                .ok_or_else(|| invalid(&target, 1, "missing client output"))?;
            let equal = if let Some(source) = source {
                declared(&source.blocks, client) == other.blocks
            } else {
                normalized(doc, "Claude Code") == normalized(other, label)
            };
            if !equal {
                return Err(invalid(&target, 1, "client instructions differ"));
            }
        }
    }
    Ok(())
}

#[test]
fn tool_blocks_are_the_only_skill_difference() {
    use super::markdown::parse;
    let p = Path::new("SKILL.md");
    let source = parse(
        p,
        "---\nname: test\n---\n# All\n{{TOOL:agy}}\nOnly here\n{{/TOOL}}\n~~~sh\necho ok\n~~~",
    )
    .unwrap();
    let shared = parse(p, "# All\n~~~sh\necho ok\n~~~").unwrap();
    assert_eq!(declared(&source.blocks, "claude"), shared.blocks);
    assert_ne!(declared(&source.blocks, "agy"), shared.blocks);
    assert_ne!(
        declared(&source.blocks, "codex"),
        parse(p, "# All\n~~~sh\nexit 0\n~~~").unwrap().blocks
    );
}
