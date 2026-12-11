//! The language detector: names, what is left out, `.gitattributes`, and a
//! real checkout.

use super::*;

fn detect(files: &[(&str, u64)], gitattributes: &str) -> Vec<LanguageShare> {
    let attrs = Attributes::parse(gitattributes);
    tally(&candidates(files.iter().copied(), &attrs), &|_| false)
}

fn names(shares: &[LanguageShare]) -> Vec<&str> {
    shares.iter().map(|s| s.name.as_str()).collect()
}

#[test]
fn a_name_says_the_language() {
    for (path, lang) in [
        ("src/main.rs", "Rust"),
        ("web/App.vue", "Vue"),
        ("web/app.ts", "TypeScript"),
        ("web/View.tsx", "TypeScript"),
        ("web/legacy.js", "JavaScript"),
        ("api/Core.csproj", "C#"),
        ("api/Service.cs", "C#"),
        ("cmd/main.go", "Go"),
        ("tool.py", "Python"),
        ("App.java", "Java"),
        ("App.kt", "Kotlin"),
        ("styles/site.scss", "SCSS"),
        ("styles/site.css", "CSS"),
        ("index.html", "HTML"),
        ("scripts/run.sh", "Shell"),
        ("db/001.sql", "SQL"),
        ("Dockerfile", "Dockerfile"),
        ("deploy/Dockerfile.dev", "Dockerfile"),
        ("Makefile", "Makefile"),
        ("CMakeLists.txt", "CMake"),
        ("config.yml", "YAML"),
        ("README.md", "Markdown"),
        ("package.json", "JSON"),
    ] {
        assert_eq!(language_of_name(path), Some(lang), "{path}");
    }
    assert_eq!(language_of_name("LICENSE"), None);
    assert_eq!(language_of_name("logo.png"), None);
}

#[test]
fn every_named_language_has_a_kind() {
    for (_, lang) in EXTENSIONS.iter().chain(FILENAMES) {
        assert!(
            LANGUAGES.iter().any(|(n, _)| n == lang),
            "{lang} is missing from LANGUAGES"
        );
    }
    assert_eq!(kind_of("Rust"), LanguageKind::Programming);
    assert_eq!(kind_of("Vue"), LanguageKind::Markup);
    assert_eq!(kind_of("JSON"), LanguageKind::Data);
    assert_eq!(kind_of("Markdown"), LanguageKind::Prose);
    assert_eq!(kind_of("SomethingOwn"), LanguageKind::Programming);
}

#[test]
fn bytes_are_summed_biggest_first_with_shares() {
    let shares = detect(
        &[
            ("src/a.ts", 600),
            ("src/b.ts", 200),
            ("src/c.rs", 100),
            ("README.md", 100),
        ],
        "",
    );
    assert_eq!(names(&shares), ["TypeScript", "Markdown", "Rust"]);
    assert_eq!(shares[0].bytes, 800);
    assert_eq!(shares[0].files, 2);
    assert!((shares[0].share - 0.8).abs() < 1e-9);
    assert_eq!(shares[0].kind, LanguageKind::Programming);
    assert_eq!(shares[1].kind, LanguageKind::Prose);
    let sum: f64 = shares.iter().map(|s| s.share).sum();
    assert!((sum - 1.0).abs() < 1e-3);
}

#[test]
fn vendored_generated_and_big_files_are_left_out() {
    let shares = detect(
        &[
            ("src/app.ts", 100),
            ("node_modules/react/index.js", 5_000),
            ("web/node_modules/x/y.ts", 5_000),
            ("vendor/lib.go", 5_000),
            ("dist/bundle.js", 5_000),
            ("Api/bin/Debug/x.cs", 5_000),
            ("Api/obj/x.cs", 5_000),
            ("target/debug/build.rs", 5_000),
            ("package-lock.json", 5_000),
            ("yarn.lock", 5_000),
            ("Cargo.lock", 5_000),
            ("public/jquery.min.js", 5_000),
            ("Form1.Designer.cs", 5_000),
            ("wwwroot/lib/bootstrap/bootstrap.css", 5_000),
            ("gradlew", 5_000),
            ("data/huge.json", MAX_FILE_BYTES + 1),
            ("empty.py", 0),
        ],
        "",
    );
    assert_eq!(names(&shares), ["TypeScript"]);
    assert_eq!(shares[0].bytes, 100);
}

#[test]
fn binaries_are_left_out() {
    let attrs = Attributes::default();
    let found = candidates([("src/app.ts", 100), ("src/blob.ts", 900)], &attrs);
    let shares = tally(&found, &|path| path == "src/blob.ts");
    assert_eq!(names(&shares), ["TypeScript"]);
    assert_eq!(shares[0].bytes, 100);
    assert!(looks_binary(b"GIF89a\0\x01"));
    assert!(!looks_binary(b"fn main() {}\n"));
    // Only the probe is looked at.
    let mut late = vec![b'a'; BINARY_PROBE_BYTES];
    late.push(0);
    assert!(!looks_binary(&late));
}

#[test]
fn gitattributes_override_the_built_in_rules() {
    let shares = detect(
        &[
            ("src/app.ts", 100),
            ("src/generated/api.ts", 1_000),
            ("third/lib.js", 1_000),
            ("vendor/ours.go", 300),
            ("docs/guide.md", 1_000),
            ("templates/page.inc", 50),
            ("api/Spec.yml", 40),
        ],
        "# comments are skipped\n\
         src/generated/** linguist-generated\n\
         third/** linguist-vendored=true\n\
         vendor/** -linguist-vendored\n\
         docs/** linguist-documentation\n\
         *.inc linguist-language=PHP\n\
         *.yml text eol=lf\n",
    );
    assert_eq!(names(&shares), ["Go", "TypeScript", "PHP", "YAML"]);
    let php = shares.iter().find(|s| s.name == "PHP").expect("php");
    assert_eq!(php.kind, LanguageKind::Programming);
}

#[test]
fn a_language_named_in_gitattributes_keeps_its_spelling() {
    let shares = detect(
        &[("lib/x.h", 10), ("lib/y.h", 10)],
        "*.h linguist-language=c++\nlib/y.h linguist-language=Objective-C\n",
    );
    assert_eq!(names(&shares), ["C++", "Objective-C"]);
}

#[test]
fn the_glob_follows_git() {
    let attrs = Attributes::parse("*.js linguist-vendored\n/root.ts linguist-vendored\n");
    assert_eq!(attrs.of("a/b/c.js").vendored, Some(true));
    assert_eq!(attrs.of("root.ts").vendored, Some(true));
    assert_eq!(attrs.of("a/root.ts").vendored, None);
    let attrs = Attributes::parse("a/*.ts linguist-generated\n**/gen/** linguist-generated\n");
    assert_eq!(attrs.of("a/x.ts").generated, Some(true));
    assert_eq!(attrs.of("a/b/x.ts").generated, None);
    assert_eq!(attrs.of("x/y/gen/z.ts").generated, Some(true));
    assert_eq!(attrs.of("gen/z.ts").generated, Some(true));
}

/// A real checkout: `ls-tree` sizes, the committed `.gitattributes`, and a
/// binary with a known extension left out by `cat-file`.
#[test]
fn a_checkout_is_counted_at_its_commit() {
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("languages-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("src")).expect("mkdir");
    std::fs::create_dir_all(dir.join("node_modules/x")).expect("mkdir");
    let sh = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .status()
            .expect("git")
            .success();
        assert!(ok, "git {args:?}");
    };
    sh(&["init", "--quiet"]);
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n".repeat(10)).expect("write");
    std::fs::write(dir.join("src/app.ts"), "export {};\n").expect("write");
    std::fs::write(dir.join("src/blob.ts"), b"\0\x01\x02binary").expect("write");
    std::fs::write(dir.join("node_modules/x/i.js"), "x".repeat(500)).expect("write");
    std::fs::write(dir.join("src/gen.rs"), "x".repeat(500)).expect("write");
    std::fs::write(
        dir.join(".gitattributes"),
        "src/gen.rs linguist-generated\n",
    )
    .expect("write");
    sh(&["add", "-A"]);
    sh(&["commit", "--quiet", "-m", "one"]);
    let commit = crate::connectors::sdk::git_checkout::head_commit(&dir).expect("head");
    // The working tree moving on changes nothing: the commit is counted.
    std::fs::write(dir.join("src/later.py"), "print(1)\n").expect("write");

    let shares = of_checkout(&dir, &commit).expect("counted");
    assert_eq!(names(&shares), ["Rust", "TypeScript"]);
    assert_eq!(shares[0].bytes, 130);
    assert_eq!(shares[1].bytes, 11);
    assert_eq!(shares[1].files, 1);
    assert!(of_checkout(&dir, "0000000000000000000000000000000000000000").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
