use super::invalid;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

static LINKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]\(([^)]+)\)").unwrap());

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Heading(usize, String),
    Text(String),
    Fence(String, String),
}
#[derive(Default)]
pub(crate) struct Document {
    headings: BTreeSet<String>,
    links: Vec<(usize, usize, String)>,
    pub(super) blocks: Vec<Block>,
    pub(super) script: Option<String>,
    pub(super) body: String,
}

fn anchor(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .collect::<String>()
        .replace(' ', "-")
}

impl Document {
    pub(crate) fn relocated(&self, text: &str, from: &Path, extra: usize) -> Option<String> {
        self.relocate_links(text, from, extra, None)
    }

    pub(crate) fn relocated_overlay(
        &self,
        text: &str,
        from: &Path,
        file: &Path,
        extra: usize,
        shared_skills: &BTreeSet<String>,
        overlay_skills: &BTreeSet<String>,
    ) -> Option<String> {
        self.relocate_links(
            text,
            from,
            extra,
            Some((file, shared_skills, overlay_skills)),
        )
    }

    fn relocate_links(
        &self,
        text: &str,
        from: &Path,
        extra: usize,
        overlay: Option<(&Path, &BTreeSet<String>, &BTreeSet<String>)>,
    ) -> Option<String> {
        let prefix = "../".repeat(from.components().count() - 1);
        let extra = "../".repeat(extra);
        let skill_prefix = overlay.map(|(file, _, _)| "../".repeat(file.components().count()));
        let mut output = String::new();
        let mut start = 0;
        let mut changed = false;
        for (_, offset, link) in &self.links {
            if let Some(target) = link.strip_prefix(&prefix)
                && (target.starts_with("cellar/") || target.starts_with("target-repo/"))
            {
                output.push_str(&text[start..*offset]);
                output.push_str(&extra);
                start = *offset;
                changed = true;
                continue;
            }
            if let (Some((_, shared, overlaid)), Some(sp)) = (overlay, &skill_prefix)
                && let Some(rest) = link.strip_prefix(sp)
            {
                let (file_part, _) = rest.split_once('#').unwrap_or((rest, ""));
                let mut comps = Path::new(file_part).components();
                if let Some(std::path::Component::Normal(skill)) = comps.next()
                    && let Some(skill) = skill.to_str()
                    && shared.contains(skill)
                    && !overlaid.contains(skill)
                    && comps.all(|c| {
                        matches!(
                            c,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
                {
                    output.push_str(&text[start..*offset]);
                    output.push_str(sp);
                    output.push_str("../../../skills/");
                    start = *offset + sp.len();
                    changed = true;
                }
            }
        }
        if !changed {
            return None;
        }
        output.push_str(&text[start..]);
        Some(output)
    }
}

pub(crate) fn parse(path: &Path, text: &str) -> io::Result<Document> {
    let mut doc = Document::default();
    let mut open = None;
    let mut code = String::new();
    let mut info = String::new();
    let frontmatter = if path.ends_with("SKILL.md") && text.starts_with("---\n") {
        text.lines()
            .skip(1)
            .position(|line| line == "---")
            .map_or(0, |n| n + 2)
    } else {
        0
    };
    let links = &*LINKS;
    let mut offset = 0;
    for (n, chunk) in text.split_inclusive('\n').enumerate() {
        let base = offset;
        offset += chunk.len();
        let raw = chunk
            .strip_suffix("\r\n")
            .or_else(|| chunk.strip_suffix('\n'))
            .unwrap_or(chunk);
        let line = raw.trim_start();
        if let Some((ch, len, _)) = open {
            if line.trim_end().len() >= len && line.trim_end().chars().all(|c| c == ch) {
                open = None;
                if info == "sh reviewed" && doc.script.replace(code.clone()).is_some() {
                    return Err(invalid(path, n + 1, "duplicate reviewed fence"));
                }
                doc.blocks.push(Block::Fence(
                    std::mem::take(&mut info),
                    std::mem::take(&mut code),
                ));
            } else {
                code.push_str(raw);
                code.push('\n');
            }
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            let ch = line.chars().next().unwrap();
            let len = line.chars().take_while(|c| *c == ch).count();
            open = Some((ch, len, n + 1));
            info = line[len..].trim().to_owned();
            continue;
        }
        if line.starts_with('#') && line.trim_start_matches('#').starts_with(' ') {
            let body = line.trim_start_matches('#');
            doc.headings.insert(anchor(body.trim()));
            doc.blocks.push(Block::Heading(
                line.len() - body.len(),
                body.trim().to_owned(),
            ));
        } else if n >= frontmatter && !line.is_empty() {
            doc.blocks.push(Block::Text(line.trim_end().to_owned()));
        }
        for capture in links.captures_iter(raw) {
            let link = &capture[1];
            if !link.starts_with("https://") && !link.starts_with("http://") {
                let offset = base + capture.get(1).unwrap().start();
                doc.links.push((n + 1, offset, link.into()));
            }
        }
        doc.body.push_str(line);
        doc.body.push('\n');
    }
    if let Some((_, _, line)) = open {
        return Err(invalid(path, line, "unclosed fence"));
    }
    Ok(doc)
}

fn links(
    root: &Path,
    docs: &BTreeMap<PathBuf, Document>,
) -> io::Result<BTreeMap<PathBuf, Vec<PathBuf>>> {
    let mut graph = BTreeMap::new();
    for (path, doc) in docs {
        let mut edges = vec![];
        for (line, _, link) in &doc.links {
            let (file, heading) = link.split_once('#').unwrap_or((link, ""));
            let target = if file.is_empty() {
                path.clone()
            } else {
                path.parent().unwrap().join(file)
            };
            let target = target
                .canonicalize()
                .map_err(|_| invalid(path, *line, "missing link"))?;
            let relative = path.strip_prefix(root).map_err(io::Error::other)?;
            let delivered = relative.starts_with("src/skills")
                || relative.starts_with("dist")
                    && relative.components().any(|c| c.as_os_str() == "skills");
            let mut allowed = vec![root.join("target-repo"), root.join("cellar")];
            if relative.starts_with("src") {
                allowed.push(root.join("src/skills"));
            } else {
                let comps: Vec<_> = relative.components().collect();
                if comps.len() >= 2 {
                    allowed.push(
                        root.join(comps[..2].iter().collect::<PathBuf>())
                            .join("skills"),
                    );
                }
                if comps.len() >= 5
                    && comps[2].as_os_str() == "targets"
                    && comps[4].as_os_str() == "skills"
                {
                    allowed.push(root.join(comps[..5].iter().collect::<PathBuf>()));
                }
            }
            if !target.starts_with(root)
                || delivered && !allowed.iter().any(|p| target.starts_with(p))
            {
                return Err(invalid(path, *line, "link outside delivered workspace"));
            }
            if !heading.is_empty()
                && !docs
                    .get(&target)
                    .is_some_and(|d| d.headings.contains(&anchor(heading)))
            {
                return Err(invalid(path, *line, "missing anchor"));
            }
            if &target != path && docs.contains_key(&target) {
                edges.push(target)
            }
        }
        graph.insert(path.clone(), edges);
    }
    Ok(graph)
}

pub(super) fn validate(root: &Path, docs: &BTreeMap<PathBuf, Document>) -> io::Result<()> {
    let graph = links(root, docs)?;
    let mut pending = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for start in graph.keys() {
        let mut stack = vec![(start, false)];
        while let Some((node, leave)) = stack.pop() {
            if leave {
                pending.remove(node);
                visited.insert(node);
                continue;
            }
            if visited.contains(node) {
                continue;
            }
            if !pending.insert(node) {
                return Err(invalid(node, 1, "delegation cycle"));
            }
            stack.push((node, true));
            stack.extend(graph[node].iter().map(|p| (p, false)));
        }
    }
    Ok(())
}

#[test]
fn anchors_and_cycles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let a = root.join("a.md");
    let b = root.join("b.md");
    for file in [&a, &b] {
        std::fs::write(file, "").unwrap()
    }
    let mut docs = BTreeMap::new();
    docs.insert(a.clone(), parse(&a, "[b](b.md#test)").unwrap());
    for (body, error) in [
        ("# Other", "missing anchor"),
        ("# Test\n[a](a.md)", "delegation cycle"),
    ] {
        docs.insert(b.clone(), parse(&b, body).unwrap());
        assert!(
            validate(&root, &docs)
                .unwrap_err()
                .to_string()
                .contains(error)
        );
    }
    assert!(
        parse(&a, "~~~\nx")
            .err()
            .unwrap()
            .to_string()
            .contains("unclosed fence")
    );
}

#[test]
fn overlay_links_relocate_shared_skills_and_keep_workspace_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let shared: BTreeSet<String> = ["prepare".into(), "publish".into(), "extra".into()].into();
    let overlaid: BTreeSet<String> = ["prepare".into(), "extra".into()].into();
    let from = Path::new("src/skills/prepare/SKILL.md");
    let text = concat!(
        "Read [Publish](../publish/SKILL.md#publish), ",
        "[Extra](../extra/SKILL.md), ",
        "[Context](../../../cellar/CONTEXT.md#context), ",
        "[Escape](../publish/../../../../models.toml).\n",
        "```md\n[Literal](../publish/SKILL.md#publish)\n```\n",
    );
    let doc = parse(from, text).unwrap();
    let moved = doc
        .relocated_overlay(text, from, Path::new("SKILL.md"), 3, &shared, &overlaid)
        .unwrap();
    assert!(moved.contains("(../../../../skills/publish/SKILL.md#publish)"));
    assert!(moved.contains("(../extra/SKILL.md)"));
    assert!(moved.contains("(../../../../../../cellar/CONTEXT.md#context)"));
    assert!(moved.contains("(../publish/../../../../models.toml)"));
    assert!(moved.contains("[Literal](../publish/SKILL.md#publish)"));

    let alpha_prepare = root.join("dist/claude/targets/alpha/skills/prepare/SKILL.md");
    let alpha_notes = root.join("dist/claude/targets/alpha/skills/prepare/notes.md");
    let shared_publish = root.join("dist/claude/skills/publish/SKILL.md");
    let beta_other = root.join("dist/claude/targets/beta/skills/other/SKILL.md");
    let models = root.join("models.toml");
    for file in [
        &alpha_prepare,
        &alpha_notes,
        &shared_publish,
        &beta_other,
        &models,
    ] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let mut docs = BTreeMap::new();
    docs.insert(
        shared_publish.clone(),
        parse(&shared_publish, "# Publish\n").unwrap(),
    );
    docs.insert(
        alpha_notes.clone(),
        parse(&alpha_notes, "# Extra\n").unwrap(),
    );
    docs.insert(beta_other.clone(), parse(&beta_other, "# Beta\n").unwrap());
    docs.insert(
        alpha_prepare.clone(),
        parse(
            &alpha_prepare,
            "[Pub](../../../../skills/publish/SKILL.md#publish) [Notes](notes.md#extra)\n",
        )
        .unwrap(),
    );
    validate(&root, &docs).unwrap();
    for (body, expected) in [
        (
            "[Pub](../../../../skills/publish/SKILL.md#wrong)\n",
            "missing anchor",
        ),
        (
            "[Beta](../../../beta/skills/other/SKILL.md)\n",
            "link outside delivered workspace",
        ),
        (
            "[Models](../../../../../../models.toml)\n",
            "link outside delivered workspace",
        ),
    ] {
        docs.insert(alpha_prepare.clone(), parse(&alpha_prepare, body).unwrap());
        assert!(
            validate(&root, &docs)
                .unwrap_err()
                .to_string()
                .contains(expected),
            "{body}"
        );
    }
}

#[test]
fn public_skill_links_resolve_in_both_installed_trees() {
    use slop_core::{paths::Paths, release::Digest};
    let temp = tempfile::tempdir().unwrap();
    let paths = Paths::new(&temp.path().canonicalize().unwrap()).unwrap();
    let root =
        crate::render::workspace::produce(&paths, &Digest::try_from("0".repeat(64)).unwrap())
            .unwrap();
    let manifest = std::fs::read_to_string(root.join("manifest.tsv")).unwrap();
    let aliases: Vec<_> = manifest
        .lines()
        .filter_map(|l| Some(l.strip_prefix("alias\t")?.split('\t').next()?.to_owned()))
        .collect();
    assert_eq!(aliases.len(), 9);
    for client in ["claude", "codex"] {
        let bundle = root.join(client).join("skills");
        let mut todo = vec![bundle.clone()];
        let mut docs = BTreeMap::new();
        while let Some(path) = todo.pop() {
            if path.is_dir() {
                todo.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|s| s == "md") {
                let text = std::fs::read_to_string(&path).unwrap();
                docs.insert(path.clone(), parse(&path, &text).unwrap());
            }
        }
        // Procedures can point back to their callers. Only lean rule ownership is acyclic.
        links(&bundle, &docs).unwrap();
        for (path, doc) in docs {
            // The older name of a skill has no source. Its one link leads to the skill itself.
            let folder = path.strip_prefix(&bundle).unwrap().iter().next().unwrap();
            if aliases.iter().any(|name| folder == name.as_str()) {
                assert_eq!(client, "codex", "{}", path.display());
                assert_eq!(doc.blocks.len(), 1, "{}", path.display());
                continue;
            }
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/skills")
                .join(path.strip_prefix(&bundle).unwrap());
            let text = std::fs::read_to_string(&source).unwrap();
            let original = parse(&source, &text).unwrap();
            assert_eq!(
                super::parity::declared(&original.blocks, client),
                doc.blocks,
                "{}",
                path.display()
            );
        }
    }
}
