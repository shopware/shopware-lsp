use super::*;
use crate::{TextSize, debug_tree};

crate::language! {
    name: "test", base: 0,
    trivia: [SPACE],
    tokens: {
        SPACE = ("SPACE", "space"),
        WORD = ("WORD", "word"),
        PUNCT = ("PUNCT", "punctuation"),
    },
    nodes: {
        ROOT = "ROOT",
        NAME = "NAME",
        CALL = "CALL",
        ERROR = "ERROR",
    }
}

const CONFIG: Config = Config {
    root_kind: ROOT,
    general_recovery_set: &[],
    error_kind: ERROR,
};

#[test]
fn checkpoints_wrap_fused_tokens_and_leave_trailing_trivia_at_the_root() {
    let source = " π.x  ! ";
    let mut tokens = Tokens::with_capacity(source, 7);
    for (kind, end) in [
        (SPACE, 1),
        (WORD, 3),
        (PUNCT, 4),
        (WORD, 5),
        (SPACE, 7),
        (PUNCT, 8),
        (SPACE, 9),
    ] {
        tokens.push(kind, end);
    }
    let mut p = Parser::new(tokens, CONFIG);
    assert_eq!(p.peek_token().unwrap().text, "π");
    let name = p.start();
    p.bump_next_n_as(3, WORD);
    let name = p.complete(name, NAME);
    let call = p.precede(name);
    let discarded = p.start();
    p.bump_as(WORD);
    p.abandon(discarded);
    assert!(p.at_end());
    let call = p.complete(call, CALL);
    let outer = p.precede(call);
    p.complete(outer, CALL);
    let (tree, errors) = p.finish();
    assert_eq!(tree.root().text().to_string(), source);
    assert!(errors.is_empty());
    assert_eq!(
        debug_tree(&tree.root()),
        r#"ROOT@0..9
  CALL@0..8
    CALL@0..8
      NAME@0..5
        SPACE@0..1 " "
        WORD@1..5 "π.x"
      SPACE@5..7 "  "
      WORD@7..8 "!"
  SPACE@8..9 " ""#
    );
}

#[test]
fn explicit_trivia_stays_inside_an_incomplete_node() {
    let source = "é  ";
    let mut tokens = Tokens::with_capacity(source, 2);
    tokens.push(WORD, 2);
    tokens.push(SPACE, 4);
    let mut p = Parser::new(tokens, CONFIG);
    let call = p.start();
    p.bump();
    p.explicitly_consume_trivia();
    assert_eq!(p.expect(PUNCT, &[]), None);
    p.complete(call, CALL);
    let (tree, errors) = p.finish();
    assert_eq!(tree.root().text().to_string(), source);
    assert_eq!(
        tree.root().first_child().unwrap().text().to_string(),
        source
    );
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].found, Kind::NONE);
    assert_eq!(
        errors[0].range,
        TextRange::new(TextSize::from(2), TextSize::from(4))
    );
}
