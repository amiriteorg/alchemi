//! Names that a change takes away. Only a name that nobody can miss is no
//! finding, so every doubt has a case here.
mod parts;

use parts::{Repo, change, changed, command, finish};
use serde_json::{Value, json};
use std::fs;

type Files<'a> = &'a [(&'a str, &'a str)];

const NONE: [u64; 0] = [];

/// The lines of the names that a review misses in a file.
fn missed(report: &Value, file: &str) -> Vec<u64> {
    let list = report["findings"].as_array().unwrap().iter();
    let list = list.filter(|f| f["rule"] == "change.removed-export" && f["file"] == file);
    list.map(|f| f["line"].as_u64().unwrap()).collect()
}

const PAGE: &str = "scripts/webpage.py";
const DRAW: &str = "import html\n\ndef ring(size):\n    return f'<i>{size}</i>'\n\ndef logo():\n    return html.escape(ring(3))\n\ndef page():\n    return logo()\n";
const PLAIN: &str =
    "import html\n\ndef logo():\n    return html.escape('')\n\ndef page():\n    return logo()\n";

/// A script loses a helper that only it has used.
fn script(others: Files) -> Vec<u64> {
    let repo = Repo::new(&[&[(PAGE, DRAW)], others].concat());
    missed(&change(&repo, &[(PAGE, PLAIN)]), PAGE)
}

#[test]
fn a_helper_that_only_its_own_script_used_can_go() {
    assert_eq!(script(&[]), NONE);
    // These say nothing about who could install it.
    for (file, text) in [
        ("pyproject.toml", "[tool.ruff]\nline-length = 90\n"),
        ("package.json", "{}"),
        ("other/setup.py", "import setuptools\nsetuptools.setup()\n"),
        ("other/pyproject.toml", "[project]\nname = 'other'\n"),
    ] {
        assert_eq!(script(&[(file, text)]), NONE, "{file}: {text}");
    }
}

#[test]
fn others_can_install_a_python_package() {
    for (file, text) in [
        ("pyproject.toml", "[project]\nname = 'page'\n"),
        ("pyproject.toml", "[build-system]\nrequires = []\n"),
        ("pyproject.toml", "[tool.poetry]\nname = 'page'\n"),
        ("pyproject.toml", "[project\n"),
        ("setup.py", "import setuptools\nsetuptools.setup()\n"),
        (
            "scripts/setup.py",
            "import setuptools\nsetuptools.setup()\n",
        ),
    ] {
        assert_eq!(script(&[(file, text)]), [3], "{file}: {text}");
    }
}

#[test]
fn a_python_name_is_missed_where_a_file_can_mean_it() {
    for (file, text) in [
        // A review reads none of these.
        (
            ".github/workflows/a.yml",
            "- run: python -c 'import scripts.webpage as w; w.ring(1)'\n",
        ),
        (
            "notes.ipynb",
            "{\"source\": [\"from webpage import ring\"]}\n",
        ),
        (
            "Makefile",
            "logo:\n\tpython -c 'from webpage import ring'\n",
        ),
        // The name comes up in a text or a comment only.
        (
            "scripts/all.py",
            "import webpage\ngetattr(webpage, 'ring')(1)\n",
        ),
        ("scripts/all.py", "import webpage  # for ring\n"),
    ] {
        assert_eq!(script(&[(file, text)]), [3], "{file}");
    }
    // Whoever loads the package doesn't have to name the module.
    let package = ("scripts/__init__.py", "from .webpage import *\n");
    let user = "from scripts import ring\nring(1)\n";
    assert_eq!(script(&[package]), NONE);
    for file in ["use.py", "tests/test_use.py"] {
        assert_eq!(script(&[package, (file, user)]), [3], "{file}");
    }
    // The change adds this file, or it takes the module away from it.
    for (text, line) in [(PLAIN, vec![3]), ("", vec![3, 6, 9])] {
        let repo = Repo::new(&[(PAGE, DRAW), package]);
        let user = "from scripts import logo, page, ring\n";
        let report = change(&repo, &[(PAGE, text), ("use.py", user)]);
        assert_eq!(missed(&report, PAGE), line, "{text}");
        let repo = Repo::new(&[(PAGE, DRAW), package, ("use.py", user)]);
        assert_eq!(missed(&change(&repo, &[(PAGE, text)]), PAGE), line);
    }
    // Inside of a package, an import doesn't have to name it.
    let inner = "from . import ring\nring(1)\n";
    for file in ["scripts/use.py", "scripts/test_use.py"] {
        assert_eq!(script(&[package, (file, inner)]), [3], "{file}");
        let repo = Repo::new(&[(PAGE, DRAW), package]);
        let report = change(&repo, &[(PAGE, PLAIN), (file, inner)]);
        assert_eq!(missed(&report, PAGE), [3], "new {file}");
        let repo = Repo::new(&[(PAGE, DRAW), package, (file, inner)]);
        let report = change(&repo, &[(PAGE, PLAIN), (package.0, "")]);
        assert_eq!(missed(&report, PAGE), [3], "old {file}");
    }
    // The module itself has the word for something else now.
    let repo = Repo::new(&[(PAGE, DRAW)]);
    let local = format!("{PLAIN}\ndef _draw():\n    ring = 1\n");
    assert_eq!(missed(&change(&repo, &[(PAGE, &local)]), PAGE), [3]);
    for (file, text) in [
        // Another ring, because nothing here leads to the module.
        ("other.py", "def ring():\n    pass\n\nring()\n"),
        ("site/style.css", ".ring { width: 1px }\n"),
        ("site/webpage.css", ".ring { width: 1px }\n"),
        // Prose can only talk about it.
        ("README.md", "`ring` in webpage.py draws a circle.\n"),
        ("docs/webpage.RST", "webpage.ring\n"),
        ("docs/webpage.markdown", "webpage.ring\n"),
        ("docs/webpage.adoc", "webpage.ring\n"),
        ("docs/webpage.txt", "webpage.ring\n"),
        (
            "scripts/all.py",
            "import webpage\nwebpage.string = 'a ringing bell'\n",
        ),
    ] {
        assert_eq!(script(&[(file, text)]), NONE, "{file}");
    }
}

/// The same script in a package that no import graph can follow.
const INNER: &str = "backend/app/draw/webpage.py";

#[test]
fn a_package_can_hand_a_python_name_on_from_any_folder() {
    let package = "backend/app/draw/__init__.py";
    let lost = |before: Files, after: Files| {
        let repo = Repo::new(&[&[(INNER, DRAW)], before].concat());
        missed(&change(&repo, &[&[(INNER, PLAIN)], after].concat()), INNER)
    };
    let [named, star, own] = [
        "from app.draw.webpage import ring\n",
        "from app.draw.webpage import *\n",
        "from . import webpage\n\nring = webpage.ring\n",
    ];
    let user = (
        "backend/app/page.py",
        "from app.draw import ring\nring(1)\n",
    );
    let settings = ("backend/settings.py", "TOOLS = ['app.draw.ring']\n");
    let notebook = ("a.ipynb", "{\"source\": [\"from app.draw import ring\"]}\n");
    for text in [named, star, own] {
        assert_eq!(lost(&[(package, text)], &[(package, "")]), NONE, "{text}");
        for other in [user, settings, notebook] {
            let case = format!("{text}{other:?}");
            assert_eq!(
                lost(&[(package, text), other], &[(package, "")]),
                [3],
                "{case}"
            );
            assert_eq!(lost(&[], &[(package, text), other]), [3], "new {case}");
        }
    }
    // The second package takes it from the first one.
    let api = ("backend/app/api/__init__.py", "from app.draw import *\n");
    let user = ("backend/app/page.py", "from app.api import ring\nring(1)\n");
    assert_eq!(lost(&[(package, star), api], &[(package, "")]), NONE);
    assert_eq!(lost(&[(package, star), api, user], &[(package, "")]), [3]);
    // This one belongs to a module that has nothing to do with it.
    let other = ("backend/app/math.py", "def ring():\n    pass\n");
    let user = ("backend/app/page.py", "from app.math import ring\nring()\n");
    assert_eq!(
        lost(&[(package, star), other, user], &[(package, "")]),
        NONE
    );
}

#[test]
fn a_name_that_the_project_never_used_can_have_other_users() {
    let removed = |before: &str, others: Files| {
        let repo = Repo::new(&[&[(PAGE, before)], others].concat());
        missed(&change(&repo, &[(PAGE, "size = 1\n")]), PAGE)
    };
    let alone = "size = 1\n\ndef ring():\n    return ring\n";
    assert_eq!(removed(alone, &[]), [3]);
    // A test shows that it works, but not who needs it.
    let test = [("tests/test_page.py", "from scripts.webpage import ring\n")];
    let repo = Repo::new(&[(PAGE, alone), test[0]]);
    let report = change(&repo, &[(PAGE, "size = 1\n"), ("tests/test_page.py", "")]);
    assert_eq!(missed(&report, PAGE), [3]);
    // A package that only loads it does not need it either.
    let package = ("scripts/__init__.py", "from .webpage import ring\n");
    assert_eq!(removed(alone, &[package]), [3]);
    // A framework can know what has a decorator, but not the decorator.
    let used = "size = 1\n\n@route\ndef ring():\n    pass\n\ndef _logo():\n    ring()\n";
    assert_eq!(removed(used, &[]), [4]);
    assert_eq!(removed(&used.replace("@route\n", ""), &[]), NONE);
    let decorator = "size = 1\n\ndef ring(f):\n    return f\n\n@ring\ndef _logo():\n    pass\n";
    assert_eq!(removed(decorator, &[]), NONE);
}

const PRIVATE: (&str, &str) = ("package.json", r#"{"private": true}"#);
const LOOP: (&str, &str) = (
    "src/loop.ts",
    "export const start = 1;\nexport const brief = () => start;\n",
);
const RUN: (&str, &str) = (
    "src/run.ts",
    "import { brief, start } from './loop';\nconsole.log(brief(), start);\n",
);
/// The module without the name, and the file that has used it.
const LESS: Files = &[
    ("src/loop.ts", "export const start = 1;\n"),
    (
        "src/run.ts",
        "import { start } from './loop';\nconsole.log(start);\n",
    ),
];

fn module(files: Files) -> Vec<u64> {
    let repo = Repo::new(&[&[LOOP, RUN], files].concat());
    missed(&change(&repo, LESS), LOOP.0)
}

#[test]
fn a_private_package_can_drop_what_it_no_longer_uses() {
    assert_eq!(module(&[PRIVATE]), NONE);
    let app = r#"{"name":"app","version":"1.0.0","private":true,"main":"src/run.ts","exports":{".":"./src/run.ts"},"bin":"run.js"}"#;
    assert_eq!(module(&[("package.json", app)]), NONE);
    assert_eq!(module(&[PRIVATE, ("src/package.json", app)]), NONE);
    assert_eq!(module(&[PRIVATE, ("other/package.json", "{}")]), NONE);
    // The change can't say so itself.
    let repo = Repo::new(&[LOOP, RUN, ("package.json", "{}")]);
    let report = change(&repo, &[LESS, &[PRIVATE]].concat());
    assert_eq!(missed(&report, LOOP.0), [2]);
}

#[test]
fn others_can_install_a_package_unless_every_manifest_denies_it() {
    assert_eq!(module(&[]), [2]);
    for text in [
        "{}",
        "{",
        r#"{"private":false}"#,
        r#"{"private":"true"}"#,
        // A build publishes these with another manifest.
        r#"{"private":true,"files":["dist"]}"#,
        r#"{"private":true,"keywords":[]}"#,
        r#"{"private":true,"publishConfig":{"access":"public"}}"#,
    ] {
        assert_eq!(module(&[("package.json", text)]), [2], "{text}");
        let inner = ("src/package.json", text);
        assert_eq!(module(&[PRIVATE, inner]), [2], "inner {text}");
        let inner = ("src/package.json", PRIVATE.1);
        assert_eq!(
            module(&[("package.json", text), inner]),
            [2],
            "outer {text}"
        );
    }
}

#[test]
fn a_manifest_that_nobody_read_says_nothing() {
    let public = ("src/package.json", "{}");
    let project = ("pyproject.toml", "[project]\nname = 'page'\n");
    for (manifest, base, gone, file, line) in [
        (PRIVATE.0, vec![LOOP, RUN, PRIVATE], LESS, LOOP.0, 2),
        (public.0, vec![LOOP, RUN, PRIVATE, public], LESS, LOOP.0, 2),
        (
            project.0,
            vec![(PAGE, DRAW), project],
            &[(PAGE, PLAIN)],
            PAGE,
            3,
        ),
    ] {
        let report = changed(&Repo::new(&base), gone, &["--exclude", manifest]);
        assert_eq!(missed(&report, file), [line], "{manifest}");
    }
    // Nobody follows a link to one.
    for (link, target, files) in [
        (
            PRIVATE.0,
            "config/a.json",
            vec![("config/a.json", PRIVATE.1)],
        ),
        (public.0, "a.json", vec![PRIVATE, ("src/a.json", public.1)]),
        // A review reads this one, but for its own folder.
        (
            public.0,
            "../other/package.json",
            vec![PRIVATE, ("other/package.json", public.1)],
        ),
    ] {
        let repo = Repo::new(&[&[LOOP, RUN], &files[..]].concat());
        std::os::unix::fs::symlink(target, repo.path().join(link)).unwrap();
        repo.commit(&[]);
        assert_eq!(
            missed(&change(&repo, LESS), LOOP.0),
            [2],
            "{link}: {target}"
        );
    }
}

#[test]
fn a_script_name_is_missed_wherever_it_still_comes_up() {
    for (file, text) in [
        (
            "src/App.vue",
            "<script setup>\nimport { brief } from './loop';\n</script>\n",
        ),
        (
            "site/index.astro",
            "---\nimport { brief } from '~/lib';\n---\n",
        ),
        ("Makefile", "run:\n\tnode -e 'brief()'\n"),
        ("src/other.ts", "// See brief().\nexport {};\n"),
        (
            "src/loop.test.ts",
            "import * as all from './loop';\nall['brief']();\n",
        ),
    ] {
        assert_eq!(module(&[PRIVATE, (file, text)]), [2], "{file}");
    }
    for (file, text) in [
        ("docs/loop.md", "Call `brief()`.\n"),
        ("CHANGES.txt", "brief is new.\n"),
        ("src/other.ts", "export const briefing = 1, inbrief = 2;\n"),
        ("src/other.ts", "export const Brief = 1;\n"),
    ] {
        assert_eq!(module(&[PRIVATE, (file, text)]), NONE, "{file}: {text}");
    }
}

#[test]
fn a_name_can_have_every_character_of_the_language() {
    for name in ["$brief", "brief$", "$", "_brief_it", "größe", "über"] {
        let [module, user] = [LOOP.1, RUN.1].map(|text| text.replace("brief", name));
        let page = format!("<script>{name}()</script>\n");
        let missed = |others: Files| {
            let files = [(LOOP.0, &*module), (RUN.0, &user), PRIVATE];
            let repo = Repo::new(&[&files, others].concat());
            missed(&change(&repo, LESS), LOOP.0)
        };
        assert_eq!(missed(&[]), NONE, "{name}");
        assert_eq!(missed(&[("src/App.vue", &page)]), [2], "{name}");
    }
}

#[test]
fn a_change_can_take_names_from_both_languages() {
    let page = (
        "src/App.vue",
        "<style>.ring {}</style><b>{{ brief() }}</b>\n",
    );
    let repo = Repo::new(&[LOOP, RUN, PRIVATE, (PAGE, DRAW), page]);
    let report = change(&repo, &[LESS, &[(PAGE, PLAIN)]].concat());
    assert_eq!(missed(&report, LOOP.0), [2]);
    assert_eq!(missed(&report, PAGE), NONE);
}

#[test]
fn a_script_name_needs_a_user_that_is_no_test() {
    let removed = |users: Files, after: Files| {
        let repo = Repo::new(&[&[LOOP, PRIVATE], users].concat());
        let report = change(&repo, &[&[LESS[0]], after].concat());
        missed(&report, LOOP.0)
    };
    assert_eq!(removed(&[], &[]), [2]);
    // The user can have another name for it.
    for text in [
        "import * as loop from './loop';\nloop.brief();\n",
        "import { brief as run } from './loop';\nrun();\n",
    ] {
        let user = ("src/run.ts", text);
        let idle = (user.0, "export {};\n");
        assert_eq!(removed(&[user], &[idle]), NONE, "{text}");
    }
    let test = (
        "src/loop.test.ts",
        "import { brief } from './loop';\nbrief();\n",
    );
    assert_eq!(removed(&[test], &[(test.0, "import './loop';\n")]), [2]);
    // Handing a name on is no use, but others can use it there.
    let index = ("src/index.ts", "export { brief } from './loop';\n");
    let empty = (index.0, "export {};\n");
    assert_eq!(removed(&[index], &[empty]), [2]);
    let user = ("src/run.ts", "import { brief } from '.';\nbrief();\n");
    let idle = (user.0, "export {};\n");
    assert_eq!(removed(&[index, user], &[empty, idle]), NONE);
    let index = (
        "src/index.ts",
        "import { brief } from './loop';\nexport { brief };\n",
    );
    assert_eq!(removed(&[index], &[empty]), [2]);
    // Its own module can use it as well.
    let own = Repo::new(&[
        PRIVATE,
        ("a.ts", "export const a = 1;\nexport const b = a + 1;\n"),
    ]);
    let report = change(&own, &[("a.ts", "export const b = 2;\n")]);
    assert_eq!(missed(&report, "a.ts"), NONE);
}

#[test]
fn a_module_goes_with_all_of_its_names() {
    let repo = Repo::new(&[LOOP, RUN, PRIVATE]);
    let gone = (LOOP.0, "");
    let report = change(&repo, &[gone, (RUN.0, "console.log(1);\n")]);
    assert_eq!(report["findings"], json!([]));
    // Somebody still needs one of the two.
    let repo = Repo::new(&[LOOP, RUN, PRIVATE]);
    let user = "import { start } from './loop';\nconsole.log(start);\n";
    let report = change(&repo, &[gone, (RUN.0, user)]);
    assert_eq!(missed(&report, LOOP.0), [1]);
    assert_eq!(report["findings"][0]["rule"], "change.missing-module");
}

#[test]
fn the_working_tree_counts_files_that_are_new_but_not_ignored() {
    let repo = Repo::new(&[LOOP, RUN, PRIVATE, (".gitignore", "build/\n")]);
    for (file, text) in LESS {
        fs::write(repo.path().join(file), text).unwrap();
    }
    let review = || {
        let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["review", ".", "--format", "json"]);
        let (_, out, _) = finish(command, None);
        missed(&serde_json::from_str(&out).unwrap(), LOOP.0)
    };
    assert_eq!(review(), NONE);
    fs::create_dir(repo.path().join("build")).unwrap();
    fs::write(repo.path().join("build/App.vue"), "brief()").unwrap();
    assert_eq!(review(), NONE);
    fs::write(repo.path().join("src/App.vue"), "brief()").unwrap();
    assert_eq!(review(), [2]);
}

#[test]
fn what_git_cannot_read_can_have_the_name() {
    let repo = Repo::new(&[LOOP, RUN, PRIVATE, ("page.html", "<p>1</p>\n")]);
    repo.commit(LESS);
    let review = || {
        let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args([
            "review", ".", "--format", "json", "--base", "HEAD~1", "--head", "HEAD",
        ]);
        let (_, out, _) = finish(command, None);
        missed(&serde_json::from_str(&out).unwrap(), LOOP.0)
    };
    assert_eq!(review(), NONE);
    let id = repo.git(&["rev-parse", "HEAD:page.html"]);
    let object = repo
        .path()
        .join(".git/objects")
        .join(&id[..2])
        .join(&id[2..]);
    fs::remove_file(object).unwrap();
    assert_eq!(review(), [2]);
}

#[test]
fn no_settings_can_hide_who_still_has_the_name() {
    let page = ("src/App.vue", "<script>brief()</script>\n");
    for files in [
        vec![(".gitattributes", "*.vue binary\n"), page],
        vec![(".gitattributes", "*.vue -diff\n"), page],
        vec![("src/page.bin", "\0brief\0")],
    ] {
        assert_eq!(module(&[&[PRIVATE], &files[..]].concat()), [2], "{files:?}");
    }
    // Whatever a user prefers for "git grep", the review reads its answer.
    let style = ("site/style.css", ".ring { width: 1px }\n");
    let repo = Repo::new(&[(PAGE, DRAW), style]);
    for (name, value) in [
        ("grep.lineNumber", "true"),
        ("grep.column", "true"),
        ("grep.fullName", "true"),
        ("grep.patternType", "perl"),
        ("color.ui", "always"),
        ("color.grep", "always"),
        ("submodule.recurse", "true"),
    ] {
        repo.git(&["config", name, value]);
    }
    assert_eq!(missed(&change(&repo, &[(PAGE, PLAIN)]), PAGE), NONE);
}

#[test]
fn nobody_reads_the_whole_project_to_find_a_user() {
    // Half of the files use one name, and all of them use the other one.
    let removed = |count: usize| {
        let files: Vec<_> = (0..count).map(|n| format!("use/{n}.ts")).collect();
        let user = "import { brief } from '../src/loop';\nbrief();\n";
        let both = format!("{user}import {{ late }} from '../src/late';\nlate();\n");
        let users = files.iter().enumerate().map(|(n, file)| {
            let text = if n % 2 == 0 { user } else { &both };
            (file.as_str(), text)
        });
        let late = ("src/late.ts", "export const late = 1;\n");
        let repo = Repo::new(&users.chain([LOOP, late, PRIVATE]).collect::<Vec<_>>());
        let idle = files.iter().map(|file| (file.as_str(), "export {};\n"));
        let gone = [LESS[0], (late.0, "export {};\n")];
        let report = change(&repo, &idle.chain(gone).collect::<Vec<_>>());
        [late.0, LOOP.0].map(|file| missed(&report, file).len())
    };
    assert_eq!(removed(1_000), [0, 0]);
    assert_eq!(removed(1_001), [0, 1]);
}

#[test]
fn a_name_can_go_from_many_files_at_once() {
    let files: Vec<_> = (0..250).map(|n| format!("app/m{n}.py")).collect();
    let config = "config.py";
    let lost = |others: Files| {
        let all = |text, module| {
            let files = files.iter().map(|file| (file.as_str(), text));
            files.chain([(config, module)]).collect::<Vec<_>>()
        };
        let user = "from config import load\n\nload()\n";
        let repo = Repo::new(&all(user, "def load():\n    return 1\n"));
        let idle = all("size = 1\n", "size = 1\n");
        missed(&change(&repo, &[&idle, others].concat()), config)
    };
    assert_eq!(lost(&[]), NONE);
    // Too many modules could have handed it to this one.
    assert_eq!(
        lost(&[("other.py", "def load():\n    pass\n\nload()\n")]),
        [1]
    );
}

#[test]
fn a_change_with_too_many_names_keeps_all_of_them() {
    let removed = |count: usize, length: usize| {
        let names: Vec<_> = (0..count).map(|n| format!("n{n:0length$}")).collect();
        let list = |start: &str| {
            names
                .iter()
                .map(|n| format!("{start}{n}\n"))
                .collect::<String>()
        };
        let module = list("export const ").replace('\n', " = 1;\n");
        let all = list("").replace('\n', ",\n");
        let user = format!("import {{\n{all}}} from './all';\nconsole.log({all});\n");
        let repo = Repo::new(&[PRIVATE, ("all.ts", &module), ("use.ts", &user)]);
        let empty = "export {};\n";
        let report = change(&repo, &[("all.ts", empty), ("use.ts", empty)]);
        missed(&report, "all.ts").len()
    };
    assert_eq!(removed(200, 3), 0);
    assert_eq!(removed(201, 3), 201);
    assert_eq!(removed(2, 199), 0);
    assert_eq!(removed(2, 200), 2);
}

#[test]
fn a_finding_ends_with_the_last_user_of_its_name() {
    let repo = Repo::new(&[LOOP, RUN, PRIVATE]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let states = |report: &Value| {
        let list = report["tasks"].as_array().unwrap().iter();
        list.map(|task| task["rule"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    repo.commit(&LESS[..1]);
    let first = repo.gate(&["--base", &base]);
    assert_eq!(states(&first), ["change.removed-export"]);
    repo.commit(&LESS[1..]);
    let second = repo.follow(&["--base", &base], Some(&first));
    assert_eq!(second["decision"], "passed", "{second:#}");
    assert_eq!(second["closed"].as_array().unwrap().len(), 1, "{second:#}");
    // Whoever uses the name again gets the finding.
    repo.commit(&[RUN]);
    let third = repo.gate(&["--base", &base]);
    assert_eq!(states(&third), ["change.removed-export"]);
}
