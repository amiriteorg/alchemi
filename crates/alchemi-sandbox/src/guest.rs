//! The fixed programs that run a stage. Every Linux backend starts the same ones.
use crate::{analyzer, helper_comparison, memory_stage, rust_stage, timing_stage};

/// An interpreter and its arguments, with the program text among them.
pub(crate) struct Program {
    pub python: bool,
    pub args: Vec<String>,
}

// Compose only trusted, embedded programs. The WSGI loader belongs inside
// its child service, not in the process running the loopback client.
pub(crate) fn python_guest(source: &str) -> String {
    source.replace(
        "# insert trusted imports.py",
        include_str!("guest/imports.py"),
    )
}

pub(crate) fn program(stage: &str) -> Program {
    let node = |text: &str, rest: &[&str]| Program {
        python: false,
        args: ["-e", text].iter().chain(rest).map(|&s| s.into()).collect(),
    };
    let python = |text: &str, rest: &[&str]| Program {
        python: true,
        args: ["-I", "-B", "-c", text]
            .iter()
            .chain(rest)
            .map(|&s| s.into())
            .collect(),
    };
    let suite = || python_guest(include_str!("guest/suite.py"));
    match stage {
        name if analyzer(name) => python(include_str!("guest/local.py"), &[name]),
        name if rust_stage(name) => {
            let mode: &[&str] = match name {
                "rust-check" => &["check"],
                "rust-tests-lean" => &["lean"],
                "rust-tests-release" => &["release"],
                _ => &[],
            };
            python(include_str!("guest/rust.py"), mode)
        }
        "render-html" => python(include_str!("guest/render.py"), &[]),
        "render-browser" => node(include_str!("guest/browser.cjs"), &["render"]),
        "python-generator" => python(include_str!("guest/generator.py"), &[]),
        "node-command" => node(include_str!("guest/command.cjs"), &[]),
        "node-api" => node(include_str!("guest/api.cjs"), &[]),
        "python-api" => python(&python_guest(include_str!("guest/api.py")), &[]),
        "browser" => node(include_str!("guest/browser.cjs"), &[]),
        "node" => node(include_str!("guest/case.cjs"), &[]),
        // Use a file entry point for node:test. Inheriting the eval
        // invocation in test workers can stall native collection.
        "node-tests" => node(
            r#"const {spawnSync} = require("node:child_process");
                const main = "/tmp/alchemi-suite.cjs";
                require("node:fs").writeFileSync(main, process.argv[1], {flag:"wx"});
                const child = spawnSync(process.execPath, [main], {
                    stdio:"inherit", timeout:7000, killSignal:"SIGKILL"
                });
                process.exit(child.status === 0 ? 0 : 125);"#,
            &[include_str!("guest/suite.cjs")],
        ),
        "pytest-discovery" => python(include_str!("guest/discovery.py"), &[]),
        "pytest-suite" => python(include_str!("guest/discovery.py"), &["suite"]),
        name if memory_stage(name) => python(
            include_str!("guest/memory.py"),
            &[&name["python-memory-".len()..], &suite()],
        ),
        name if helper_comparison(name) || timing_stage(name) => python(&suite(), &[name]),
        "python-image-tests" => python(&suite(), &["image-comparison"]),
        "python-tests" | "python-tool-tests" | "python-helper-tests" => python(&suite(), &[]),
        "python" => python(&python_guest(include_str!("guest/case.py")), &[]),
        _ => node(include_str!("guest/sandbox.cjs"), &[stage]),
    }
}
