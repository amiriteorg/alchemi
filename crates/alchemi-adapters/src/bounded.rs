//! Some broken code keeps the parser busy without end, such as
//! `(<>&c</>A=[:t];}` in a file with elements. No file may stop a review, so
//! each text has a limit.
use crate::memory;
use std::{
    ops::ControlFlow,
    time::{Duration, Instant},
};
use tree_sitter::{ParseOptions, ParseState, Parser, Tree};

/// The slowest real file needs less than a second.
pub(crate) const TIME: Duration = Duration::from_secs(30);

/// Parse a text, or give up.
pub(crate) fn parse(parser: &mut Parser, text: &[u8], time: Duration) -> Option<Tree> {
    // The parser reports after every hundred steps. No real file needs more
    // than one report for 30 bytes.
    let mut reports = 1 + text.len();
    let start = Instant::now();
    let mut progress = |_: &ParseState| {
        reports -= 1;
        // The other half is for a single step, which nothing can stop.
        let full = memory::held() > memory::LIMIT / 2;
        if reports == 0 || full || start.elapsed() > time {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let mut read = |at: usize, _| text.get(at..).unwrap_or_default();
    let tree = parser.parse_with_options(&mut read, None, Some(options));
    // Otherwise the next text would go on where this one stopped.
    parser.reset();
    tree
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elements() -> Parser {
        let mut parser = Parser::new();
        let language = tree_sitter_typescript::LANGUAGE_TSX.into();
        parser.set_language(&language).unwrap();
        parser
    }

    #[test]
    fn code_that_keeps_the_parser_busy_is_given_up() {
        let mut parser = elements();
        let start = Instant::now();
        assert!(parse(&mut parser, b"(<>&c</>A=[:t];}", TIME).is_none());
        // Short code ends long before the time is over.
        assert!(start.elapsed() < TIME / 3);
        // The next text has nothing to do with it.
        let code = b"const a = <p>b</p>;";
        let tree = parse(&mut parser, code, TIME).unwrap();
        assert!(!tree.root_node().has_error());
        assert_eq!(tree.root_node().byte_range(), 0..code.len());
    }

    #[test]
    fn a_text_has_a_limited_time() {
        let mut parser = elements();
        let code = "a;".repeat(1_000);
        assert!(parse(&mut parser, code.as_bytes(), Duration::ZERO).is_none());
        assert!(parse(&mut parser, code.as_bytes(), TIME).is_some());
    }

    #[test]
    fn dense_code_is_no_reason_to_give_up() {
        let mut parser = elements();
        for code in [
            ";",
            "a<b>(c);",
            "a<b,",
            "[a,[b]],",
            "-+!~a,",
            "(a,(b,(c))),",
            "<a/>,",
        ] {
            let code = format!("a={}0;", code.repeat(10_000));
            let tree = parse(&mut parser, code.as_bytes(), TIME);
            assert!(tree.is_some(), "{}", &code[..12]);
        }
    }
}
