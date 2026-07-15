use super::parsers;
use ast_grep_core::language::Language;
use ast_grep_core::matcher::{Pattern, PatternBuilder, PatternError};
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc, TSLanguage};
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug)]
pub struct R;

impl Language for R {
  fn kind_to_id(&self, kind: &str) -> u16 {
    self.get_ts_language().id_for_node_kind(kind, true)
  }

  fn field_to_id(&self, field: &str) -> Option<u16> {
    self
      .get_ts_language()
      .field_id_for_name(field)
      .map(|f| f.get())
  }

  fn expando_char(&self) -> char {
    // tree-sitter-r accepts this prefix for patterns, while R source does not.
    '_'
  }

  fn pre_process_pattern<'q>(&self, query: &'q str) -> Cow<'q, str> {
    pre_process_pattern(query)
  }

  fn build_pattern(&self, builder: &PatternBuilder) -> Result<Pattern, PatternError> {
    builder.build(|src| StrDoc::try_new(src, *self))
  }
}

impl LanguageExt for R {
  fn get_ts_language(&self) -> TSLanguage {
    parsers::language_r()
  }
}

fn pre_process_pattern(query: &str) -> Cow<'_, str> {
  let dollars = classify_dollars(query);
  let mut ret = String::with_capacity(query.len());
  let mut chars = query.char_indices().peekable();

  while let Some((index, c)) = chars.next() {
    if c != '$' {
      ret.push(c);
      continue;
    }

    let in_literal = dollars.literals.contains(&index);
    let is_operator = dollars.operators.contains(&index);
    let follows_operator = index > 0 && dollars.operators.contains(&(index - 1));
    if in_literal || (is_operator && !follows_operator) {
      ret.push('$');
      continue;
    }

    let mut count = 1;
    while chars.peek().is_some_and(|(next, c)| {
      *c == '$' && !dollars.literals.contains(next) && !dollars.operators.contains(next)
    }) {
      chars.next();
      count += 1;
    }
    let is_meta = chars
      .peek()
      .is_some_and(|(_, c)| matches!(c, 'A'..='Z' | '_'))
      || count == 3;
    ret.extend(std::iter::repeat_n(if is_meta { '_' } else { '$' }, count));
  }

  Cow::Owned(ret)
}

#[derive(Default)]
struct PatternDollars {
  operators: HashSet<usize>,
  literals: HashSet<usize>,
}

fn classify_dollars(query: &str) -> PatternDollars {
  let mut parser = tree_sitter::Parser::new();
  if parser.set_language(&parsers::language_r()).is_err() {
    return PatternDollars::default();
  }
  let Some(tree) = parser.parse(query, None) else {
    return PatternDollars::default();
  };
  let mut dollars = PatternDollars::default();
  collect_dollars(tree.root_node(), query.as_bytes(), &mut dollars);
  dollars
}

fn collect_dollars(node: tree_sitter::Node, source: &[u8], out: &mut PatternDollars) {
  if node.kind() == "extract_operator" {
    if let Some(operator) = node.child_by_field_name("operator") {
      if operator.kind() == "$"
        && has_extract_lhs(source, operator.start_byte())
        && dollar_run_len(source, operator.start_byte()) < 3
      {
        out.operators.insert(operator.start_byte());
      }
    }
  }

  let protects_content = matches!(node.kind(), "string_content" | "comment")
    || (node.kind() == "identifier" && source.get(node.start_byte()) == Some(&b'`'));
  if protects_content {
    for (offset, byte) in source[node.byte_range()].iter().enumerate() {
      if *byte == b'$' {
        out.literals.insert(node.start_byte() + offset);
      }
    }
    return;
  }

  let mut cursor = node.walk();
  for child in node.children(&mut cursor) {
    collect_dollars(child, source, out);
  }
}

fn has_extract_lhs(source: &[u8], operator: usize) -> bool {
  let Some(previous) = source[..operator]
    .iter()
    .rfind(|byte| !byte.is_ascii_whitespace())
  else {
    return false;
  };
  !matches!(
    previous,
    b':'
      | b'@'
      | b'('
      | b'['
      | b'{'
      | b','
      | b'='
      | b'+'
      | b'-'
      | b'*'
      | b'/'
      | b'!'
      | b'&'
      | b'|'
      | b'<'
      | b'>'
      | b'~'
  )
}

fn dollar_run_len(source: &[u8], at: usize) -> usize {
  let start = source[..at]
    .iter()
    .rposition(|byte| *byte != b'$')
    .map_or(0, |index| index + 1);
  let end = source[at + 1..]
    .iter()
    .position(|byte| *byte != b'$')
    .map_or(source.len(), |index| at + 1 + index);
  end - start
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::test::{test_match_lang, test_non_match_lang, test_replace_lang};

  fn test_match(query: &str, source: &str) {
    test_match_lang(query, source, R);
  }

  fn test_non_match(query: &str, source: &str) {
    test_non_match_lang(query, source, R);
  }

  #[test]
  fn test_pattern_preprocessing() {
    assert_eq!(pre_process_pattern("$VALUE"), "_VALUE");
    assert_eq!(pre_process_pattern("data$Column"), "data$Column");
    assert_eq!(pre_process_pattern("data $Column"), "data $Column");
    assert_eq!(pre_process_pattern("$OBJECT@$FIELD"), "_OBJECT@_FIELD");
    assert_eq!(
      pre_process_pattern("function($ARG)$BODY"),
      "function(_ARG)_BODY"
    );
    assert_eq!(pre_process_pattern("if($COND)$YES"), "if(_COND)_YES");
    assert_eq!(pre_process_pattern("\"cost: $USD\""), "\"cost: $USD\"");
  }

  #[test]
  fn test_pattern() {
    test_match(
      "$NAME <- function($ARG) $BODY",
      "increment <- function(x) x + 1",
    );
    test_match("$NAME = \\($ARG) $BODY", "increment = \\(x) x + 1");
    test_match("$PKG::$FUN($$$ARGS)", "stats::median(values, na.rm = TRUE)");
    test_match("$OBJECT$Column", "data$Column");
    test_match("$OBJECT $Column", "data $Column");
    test_match("$OBJECT@$FIELD", "object@Slot");
    test_match(
      "$NAME <- function($ARG)$BODY",
      "increment <- function(x)x + 1",
    );
    test_match("\"cost: $USD\"", "\"cost: $USD\"");
    test_match("$LHS |> $FUN($$$ARGS)", "values |> mean(na.rm = TRUE)");
    test_non_match("$NAME <- function($ARG) $ARG", "identity <- function(x) y");
  }

  #[test]
  fn test_replace() {
    let ret = test_replace_lang(
      "increment <- function(x) x + 1",
      "$NAME <- function($ARG) $BODY",
      "$NAME <- \\($ARG) $BODY",
      R,
    );
    assert_eq!(ret, "increment <- \\(x) x + 1");

    let ret = test_replace_lang(
      "values |> mean(na.rm = TRUE)",
      "$LHS |> $FUN($$$ARGS)",
      "$FUN($LHS, $$$ARGS)",
      R,
    );
    assert_eq!(ret, "mean(values, na.rm = TRUE)");

    let ret = test_replace_lang("object@Slot", "$OBJECT@$FIELD", "copy@$FIELD", R);
    assert_eq!(ret, "copy@Slot");
  }
}
