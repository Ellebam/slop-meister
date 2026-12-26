use slop_testkit::api::TestHome;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const WORDS: &str = "title: Backup check\nsection: This week\nnumber: How long? | 12 min | 7 runs | 19 min | 7 runs\n";

fn build(folder: &Path, words: &str) -> Output {
    fs::write(folder.join("words.txt"), words).unwrap();
    Command::new(env!("CARGO_BIN_EXE_slop"))
        .current_dir(folder)
        .args([
            "bloom",
            "build",
            "--words",
            "words.txt",
            "--page",
            "page.html",
        ])
        .output()
        .unwrap()
}

/// The words are refused with exit code 2, the line and the reason, and no page is there.
fn refused(folder: &Path, words: &str, line: usize, why: &str) {
    let out = build(folder, words);
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{words}\n{error}");
    assert!(
        error.contains(&format!("line {line}: ")) && error.contains(why),
        "{words}\n{error}"
    );
    assert!(!folder.join("page.html").exists(), "{words}");
}

#[test]
fn words_become_one_page_and_stay_words() {
    let folder = TestHome::new().unwrap();
    let words = format!("{WORDS}card: <script>alert(1)</script> | \"&\" | </style>\n");
    let out = build(folder.path(), &words);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = fs::read_to_string(folder.path().join("page.html")).unwrap();
    assert!(
        page.contains("&lt;script&gt;alert(1)&lt;/script&gt;") && page.contains("&lt;/style&gt;")
    );
    assert!(!page.contains("<script") && page.matches("</style>").count() == 1);
    assert!(page.contains("default-src 'none'") && page.contains("SIL Open Font License"));
    // The example in the help is the first thing that an agent copies.
    let help = Command::new(env!("CARGO_BIN_EXE_slop"))
        .args(["bloom", "build", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    let (_, example) = help.split_once("Shortest example:").unwrap();
    let out = build(folder.path(), example);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn wrong_words_name_the_line_and_leave_no_page() {
    let folder = TestHome::new().unwrap();
    for (tail, line, why) in [
        ("nubmer: a | b", 4, "no block \"nubmer\""),
        ("card: Only a heading", 4, "card needs 2 to 3 filled parts"),
        ("card: a | | c", 4, "card needs 2 to 3 filled parts"),
        ("card: a | b | c | d", 4, "card needs 2 to 3 filled parts"),
        ("text: fine\n- a row", 5, "text takes no rows"),
        (
            "bars: a | b | c\n- One | 3 h\n- Two",
            6,
            "a row of bars needs 2 filled parts",
        ),
        (
            "bars: a | b | c\n- One | 3 h\n- Two | 30 min",
            6,
            "another unit",
        ),
        (
            "number: a | 4 days 12 h | b | 6 days 12 h | c",
            4,
            "\"4 days 12 h\" holds two numbers. Give two bar lengths as part 7",
        ),
        (
            "bars: a | b | c\n- One | 2 h 30 min\n- Two | 3 h 30 min",
            5,
            "holds two numbers. Write one figure in one unit",
        ),
        ("steps:", 4, "at least 1 rows"),
        (
            "table: a\n- One | Two\n- One",
            6,
            "this row has 1 cells, the head has 2",
        ),
        ("title: Again", 4, "only once"),
        (
            "decision: Now? | 7\n- Yes | Good\ndecision: Later? | 7\n- Yes | Good",
            6,
            "decision 7 stands twice",
        ),
        ("language: xx", 4, "en or de"),
    ] {
        refused(folder.path(), &format!("{WORDS}{tail}\n"), line, why);
    }
    refused(folder.path(), "section: No title\n", 1, "needs a title");
}

#[test]
fn pictures_come_only_from_named_harmless_files_of_the_worktree() {
    let outer = TestHome::new().unwrap();
    let folder = outer.path().join("work");
    fs::create_dir_all(folder.join(".git")).unwrap();
    let good = r##"<svg viewBox="0 0 9 9"><defs><path id="a" d="M 1 1 L 8 8"/></defs><use href="#a"/></svg>"##;
    fs::write(outer.path().join("outside.svg"), good).unwrap();
    std::os::unix::fs::symlink("../outside.svg", folder.join("link.svg")).unwrap();
    fs::write(folder.join("words.png"), "not a picture").unwrap();
    fs::write(folder.join("big.png"), vec![0; 1024 * 1024 + 1]).unwrap();
    for (name, inside) in [
        ("script", "<script>alert(1)</script>"),
        ("handler", r#"<path onload="alert(1)" d="M0 0"/>"#),
        ("frame", "<foreignObject><p>x</p></foreignObject>"),
        ("image", r#"<image href="https://example.com/a.png"/>"#),
        ("href", r#"<use href="https://example.com/a.svg#a"/>"#),
        (
            "css",
            r#"<path style="fill:url(https://example.com/a)" d="M0 0"/>"#,
        ),
        (
            "coded",
            r#"<path style="fill:u&#114;l(//example.com/a)" d="M0 0"/>"#,
        ),
        ("entity", "<text>&x;</text>"),
        ("capitals", r#"<use HREF="//example.com/a.svg#a"/>"#),
        ("twice", r#"<path id="a" ID="b" d="M0 0"/>"#),
    ] {
        let text = format!(r#"<svg viewBox="0 0 9 9">{inside}</svg>"#);
        fs::write(folder.join(format!("{name}.svg")), text).unwrap();
    }
    let endless = r#"<svg width="NaN" height="inf"></svg>"#;
    fs::write(folder.join("endless.svg"), endless).unwrap();
    fs::write(folder.join("two.svg"), format!("{good}\n{good}")).unwrap();
    fs::write(folder.join("words.svg"), format!("word {good}")).unwrap();
    let header = "<?xml version=\"1.0\"?>\n<!-- made by a program -->\n";
    fs::write(folder.join("empty.svg"), header).unwrap();
    for (file, why) in [
        ("../outside.svg", "outside the worktree"),
        ("link.svg", "outside the worktree"),
        ("missing.svg", "no picture"),
        ("words.png", "complete PNG or JPEG"),
        ("big.png", "larger than 1 MiB"),
        ("script.svg", "<script> is not allowed"),
        ("handler.svg", "a script is not allowed"),
        ("frame.svg", "<foreignObject> is not allowed"),
        ("image.svg", "<image> is not allowed"),
        ("href.svg", "an outside link is not allowed"),
        ("css.svg", "an outside link is not allowed"),
        ("coded.svg", "an outside link is not allowed"),
        ("entity.svg", "unknown name"),
        ("capitals.svg", "an outside link is not allowed"),
        ("twice.svg", "a broken tag"),
        ("endless.svg", "needs a viewBox"),
        ("two.svg", "exactly one <svg>"),
        ("words.svg", "exactly one <svg>"),
        ("empty.svg", "it is cut off"),
    ] {
        refused(
            &folder,
            &format!("{WORDS}picture: {file} | alt | below\n"),
            4,
            why,
        );
    }
    // Drawing programs name their format. Names that belong to the page and styles that would
    // place a part outside the drawing are left out, also in capital letters.
    let loose = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9" style="position:fixed;color:#00f">
<rect id="b" CLASS="answer" Data-number="1" tabindex="0" style="INSET:0;fill:url( #b );stroke:#ff0000"/></svg>"##;
    fs::write(folder.join("loose.svg"), loose).unwrap();
    fs::write(folder.join("good.svg"), good).unwrap();
    fs::write(folder.join("exported.svg"), format!("{header}{good}\n")).unwrap();
    let two = "picture: good.svg | One | below\n".repeat(2);
    let four = format!(
        "{WORDS}{two}picture: loose.svg | Three | below\npicture: exported.svg | Four | below\n"
    );
    let out = build(&folder, &four);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = fs::read_to_string(folder.join("page.html")).unwrap();
    assert!(page.contains(r#"viewBox="0 0 9 9" style="color:#00f">"#));
    assert!(page.contains(r##"<rect id="p3-b" style="fill:url(#p3-b );stroke:#ff0000"/>"##));
    // Two drawings with the same names inside do not mix, and their lines stay as they are.
    assert!(page.contains(r#"d="M 1 1 L 8 8""#));
    assert!(page.contains(r##"id="p1-a""##) && page.contains(r##"href="#p2-a""##));
    assert!(page.contains(r##"href="#p4-a""##));
}
