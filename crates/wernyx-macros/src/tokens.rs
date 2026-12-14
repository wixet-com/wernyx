//! Token helpers shared by the macros.

use proc_macro2::{Ident, Spacing, TokenStream, TokenTree};
use syn::{Result, parse::ParseStream};

/// Tracks `<…>` nesting, so that the commas of `HashMap<K, V>` are not taken as separators of
/// attribute items. Parentheses, brackets and braces are already single token trees.
#[derive(Default)]
struct Separators {
    angle: usize,
    arrow: bool,
}

impl Separators {
    /// Whether `token` is a comma that separates two top-level items.
    fn is_separator(&mut self, token: &TokenTree) -> bool {
        let TokenTree::Punct(punct) = token else {
            self.arrow = false;
            return false;
        };
        let separator = match punct.as_char() {
            ',' => self.angle == 0,
            '<' => {
                self.angle += 1;
                false
            }
            // The `>` of `->` does not close a generic argument list.
            '>' if !self.arrow => {
                self.angle = self.angle.saturating_sub(1);
                false
            }
            _ => false,
        };
        self.arrow = punct.as_char() == '-' && punct.spacing() == Spacing::Joint;
        separator
    }
}

/// The leading identifier of each top-level item of an attribute's arguments:
/// `get, path = "/a", security(...)` gives `get`, `path` and `security`.
pub(crate) fn top_level_keys(tokens: TokenStream) -> Vec<Ident> {
    let mut separators = Separators::default();
    let mut keys = Vec::new();
    let mut at_start = true;
    for token in tokens {
        if at_start && let TokenTree::Ident(ident) = &token {
            keys.push(ident.clone());
        }
        at_start = separators.is_separator(&token);
    }
    keys
}

/// Consumes the rest of a nested meta item (`= value` or `(...)`) up to the next top-level
/// comma, so that options the macro does not translate are skipped.
pub(crate) fn skip_value(input: ParseStream) -> Result<()> {
    input.step(|cursor| {
        let mut separators = Separators::default();
        let mut rest = *cursor;
        while let Some((token, next)) = rest.token_tree() {
            if separators.is_separator(&token) {
                return Ok(((), rest));
            }
            rest = next;
        }
        Ok(((), rest))
    })
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn keys_ignore_commas_inside_generics_and_groups() {
        let keys = top_level_keys(quote! {
            get, path = "/a", value_type = HashMap<String, Vec<u8>>,
            params(A, B), handler = fn(u8, u8) -> Option<u8>, security(())
        });
        let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
        assert_eq!(
            keys,
            ["get", "path", "value_type", "params", "handler", "security"]
        );
    }
}
