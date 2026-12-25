//! Unsafe code, and the comments that say why some code is right.
use super::Reader;
use alchemi_graph::cargo::{Doubt, Rule, Source};
use tree_sitter::Node;

/// What a comment has to be about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum About {
    /// Why unsafe code keeps the rules of the language.
    Safety,
    /// Why an error cannot happen or does not matter.
    Failure,
}

impl About {
    /// The start of a word is enough.
    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Safety => &[
                "safe",
                "sound",
                "invariant",
                "valid",
                "null",
                "align",
                "initiali",
                "bounds",
                "alias",
                "guarantee",
                "always",
                "never",
                "lifetime",
                "exclusive",
                "owns",
                "must",
                "undefined",
            ],
            Self::Failure => &[
                "fail",
                "panic",
                "unwrap",
                "error",
                "always",
                "never",
                "cannot",
                "can't",
                "infallible",
                "guarantee",
                "effort",
                "optional",
                "matter",
                "harmless",
                "purpose",
            ],
        }
    }

    pub fn told(self, text: &str) -> bool {
        let text = text.to_ascii_lowercase();
        let mut words = self.words().iter();
        words.any(|word| text.contains(word)) || self == Self::Failure && ignores(&text)
    }
}

/// Whether a text has a word such as "ignored". A file such as ".gitignore" is
/// none.
pub(super) fn ignores(text: &str) -> bool {
    let mut found = text.match_indices("ignor");
    found.any(|(at, _)| !text[..at].ends_with(char::is_alphabetic))
}

/// A comment without a directive for a tool, such as `nosemgrep: unsafe-block`.
/// The name of a rule is no reason.
fn without_directive(text: &str) -> &str {
    let bare = text.trim_start_matches(['/', '*', '!', ' ']);
    let Some(rest) = bare.strip_prefix("nosemgrep") else {
        return text;
    };
    let rules = rest.strip_prefix(':').map(str::trim_start);
    rules.map_or(rest, |rules| {
        rules.split_once(' ').map_or("", |(_, rest)| rest)
    })
}

/// Comments and attributes on lines that follow each other.
#[derive(Default)]
pub(super) struct Run {
    first: usize,
    last: usize,
    /// Its last byte.
    end: usize,
    /// It has its lines for itself, so it belongs to what comes next.
    alone: bool,
    safety: bool,
    failure: bool,
    /// It says when a function panics,
    pub panics: bool,
    /// or that nobody has to know when something in it fails.
    pub tries: bool,
}

/// Some code that needs a reason.
struct Site {
    doubt: Doubt,
    about: About,
    /// The lines from the start of the statement around it to its own end.
    first: usize,
    last: usize,
}

#[derive(Default)]
pub(super) struct Reasons {
    runs: Vec<Run>,
    sites: Vec<Site>,
    /// The depth of each block around the walk and the line of the statement
    /// in it.
    blocks: Vec<(usize, usize)>,
}

/// Nobody wrote a longer line by hand.
const COLUMNS: usize = 1000;

/// Whether an attribute stands for a comment, such as `#[doc = "Safe."]`.
fn documents(text: &str) -> bool {
    let mut parts = text.split("doc").skip(1);
    parts.any(|rest| rest.trim_start().starts_with('='))
}

impl Reasons {
    pub fn at(&mut self, node: Node, depth: usize) {
        while self.blocks.last().is_some_and(|(at, _)| *at >= depth) {
            self.blocks.pop();
        }
        let line = node.start_position().row;
        if let Some((at, first)) = self.blocks.last_mut()
            && *at + 1 == depth
            && node.is_named()
        {
            *first = line;
        }
        if matches!(
            node.kind(),
            "source_file" | "block" | "declaration_list" | "match_block"
        ) {
            self.blocks.push((depth, line));
        }
    }

    /// A comment, or an attribute between comments and what they are about.
    pub fn note(&mut self, node: Node, source: &str) {
        let (start, end) = (node.start_position(), node.end_position());
        let text = without_directive(&source[node.byte_range()]);
        // An attribute such as #[must_use] says nothing about the code.
        let says = node.kind() != "attribute_item" || documents(text);
        // Nobody sees here what another file says.
        let elsewhere = says && text.contains("include_str!");
        let told = |about: About| says && (elsewhere || about.told(text));
        let line = node.start_byte().saturating_sub(start.column);
        let alone = start.column <= COLUMNS && source[line..node.start_byte()].trim().is_empty();
        let follows = |run: &Run| alone && run.alone && run.last + 1 >= start.row;
        if !self.runs.last().is_some_and(follows) {
            self.runs.push(Run {
                first: start.row,
                alone,
                ..Run::default()
            });
        }
        let run = self.runs.last_mut().expect("the one with this node");
        // A documentation comment ends at the start of the next line.
        run.last = end.row - usize::from(end.column == 0);
        run.end = node.end_byte();
        run.safety |= told(About::Safety);
        run.failure |= told(About::Failure);
        run.panics |= elsewhere || text.contains("# Panics") || text.contains("track_caller");
        let text = text.to_ascii_lowercase();
        let fails = text.contains("error") || text.contains("fail");
        run.tries |= text.contains("effort") || fails && ignores(&text);
    }

    /// The comments and attributes right in front of an item.
    pub fn above(&self, node: Node, source: &str) -> Option<&Run> {
        let run = self.runs.last()?;
        let between = &source[run.end..node.start_byte()];
        (run.alone && between.trim().is_empty()).then_some(run)
    }

    /// Doubt some code unless a comment near it is about the right thing.
    pub fn add(&mut self, doubt: Doubt, about: About, last: usize) {
        let first = self.blocks.last().map_or(0, |(_, line)| *line);
        self.sites.push(Site {
            doubt,
            about,
            first,
            last,
        });
    }

    pub fn finish(self, found: &mut Source) {
        let mut before = None;
        let (safety, failure): (Vec<_>, Vec<_>) = (
            self.runs.iter().filter(|run| run.safety).collect(),
            self.runs.iter().filter(|run| run.failure).collect(),
        );
        for site in self.sites {
            let runs = match site.about {
                About::Safety => &safety,
                About::Failure => &failure,
            };
            // Skip those that end before the line above.
            let at = runs.partition_point(|run| run.last + 1 < site.first);
            let near = runs[at..].iter().take(2).any(|run| {
                let above = run.alone && run.last + 1 == site.first;
                above || run.last >= site.first && run.first <= site.last
            });
            // One comment can speak for several statements after it.
            let shared = before == Some((site.about, site.first));
            if near || shared {
                before = Some((site.about, site.last + 1));
            } else {
                found.doubts.push(site.doubt);
            }
        }
    }
}

impl<'t> Reader<'t, '_> {
    /// The start of a type, a trait or a name, without line breaks.
    fn one_line(&self, node: Option<Node<'t>>) -> String {
        let text = super::short(node.map_or("", |node| self.text(node)));
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Unsafe code. Its author, or its callers, have to keep it right.
    pub(super) fn promises(&mut self, node: Node<'t>, scope: usize) {
        let doubt = |rule: Rule, evidence: String| Doubt {
            rule,
            line: node.start_position().row + 1,
            scope,
            library: false,
            evidence,
        };
        match node.kind() {
            "unsafe_block" => {
                let evidence = match self.function() {
                    // It has to keep what its own callers promise.
                    Some(function) if function.promise => return,
                    Some(function) => {
                        format!(
                            "No comment says why the unsafe block in {} is safe.",
                            function.name
                        )
                    }
                    None => "No comment says why this unsafe block is safe.".into(),
                };
                let last = node.end_position().row;
                self.reasons
                    .add(doubt(Rule::Unsafe, evidence), About::Safety, last);
            }
            "impl_item" if node.child(0).is_some_and(|word| word.kind() == "unsafe") => {
                let kind = node.child_by_field_name("type");
                let evidence = format!(
                    "No comment says why {} can be {}.",
                    self.one_line(kind),
                    self.one_line(node.child_by_field_name("trait"))
                );
                let last = kind.map_or(0, |kind| kind.end_position().row);
                self.reasons
                    .add(doubt(Rule::Unsafe, evidence), About::Safety, last);
            }
            "function_item" | "trait_item" => {
                let mut cursor = node.walk();
                let mut inside = node.named_children(&mut cursor);
                let shown = inside.find(|node| node.kind() == "visibility_modifier");
                let above = self.reasons.above(node, self.source);
                if shown.is_none_or(|shown| self.text(shown) != "pub")
                    || above.is_some_and(|run| run.safety)
                {
                    return;
                }
                let name = self.one_line(node.child_by_field_name("name"));
                let evidence =
                    format!("The documentation of {name} does not say what makes it safe.");
                self.found.doubts.push(doubt(Rule::Contract, evidence));
            }
            _ => {}
        }
    }
}
