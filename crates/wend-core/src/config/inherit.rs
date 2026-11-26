//! `inherits`: an item of a table of items that is another item with changes.
//!
//! In `[languages.rust_v2]`, `inherits = "rust"` makes the table what `[languages.rust]` is, with
//! what `rust_v2` says laid over it, field by field and sub-table by sub-table. The parent is
//! resolved first, so it can inherit too, and the `inherits` key is gone afterwards, so whatever
//! reads the table afterwards sees an ordinary one. An item whose name starts with `_` is only for
//! inheriting from: it is taken out once the others have used it.
//!
//! It works on any table whose children are named items, so a collection that wants it only has
//! to be passed to `resolve`.

use std::collections::BTreeMap;

use toml_edit::{Item, Table};

use super::{Error, Result, merge};

/// What marks an item that is only for inheriting from.
const TEMPLATE: &str = "_";

/// The key that names the parent.
const INHERITS: &str = "inherits";

/// Resolves `inherits` among the items of `items`, which are the tables of the collection called
/// `collection`, and takes out the ones that are only for inheriting from.
pub(super) fn resolve(collection: &'static str, items: &mut Table) -> Result<()> {
    let mut resolver = Resolver {
        collection,
        items,
        done: BTreeMap::new(),
        stack: vec![],
    };
    let names: Vec<String> = resolver
        .items
        .iter()
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in &names {
        resolver.item(name)?;
    }
    let Resolver { done, .. } = resolver;
    for name in names {
        if name.starts_with(TEMPLATE) {
            items.remove(&name);
        } else if let Some(table) = done.get(&name) {
            items.insert(&name, Item::Table(table.clone()));
        }
        // What isn't a table is left as it is, for whatever reads the item to say what is wrong
    }
    Ok(())
}

struct Resolver<'a> {
    collection: &'static str,
    items: &'a Table,
    /// The items that are resolved, so each is only worked out once.
    done: BTreeMap<String, Table>,
    /// The items being resolved, to find one that inherits from itself.
    stack: Vec<String>,
}

impl Resolver<'_> {
    /// Returns the item `name` with its parents laid under it.
    fn item(&mut self, name: &str) -> Result<Table> {
        if let Some(table) = self.done.get(name) {
            return Ok(table.clone());
        }
        if self.stack.iter().any(|open| open == name) {
            return Err(Error::InheritsLoop {
                collection: self.collection,
                name: name.into(),
            });
        }
        // Only a table is an item, anything else in the collection is left as it is
        let Some(table) = self
            .items
            .get(name)
            .and_then(|item| item.clone().into_table().ok())
        else {
            return Ok(Table::new());
        };
        self.stack.push(name.to_owned());
        let resolved = self.lay_over_parent(name, table);
        self.stack.pop();
        let resolved = resolved?;
        self.done.insert(name.to_owned(), resolved.clone());
        Ok(resolved)
    }

    /// Puts what `table` says over its parent's table, if it names one.
    fn lay_over_parent(&mut self, name: &str, mut table: Table) -> Result<Table> {
        let Some(inherits) = table.remove(INHERITS) else {
            return Ok(table);
        };
        let wrong = || Error::InheritsNotAName {
            collection: self.collection,
            name: name.into(),
        };
        let parent = inherits.as_str().ok_or_else(wrong)?.to_owned();
        if self
            .items
            .get(&parent)
            .is_none_or(|item| item.as_table_like().is_none())
        {
            return Err(Error::InheritsMissing {
                collection: self.collection,
                name: name.into(),
                parent: parent.into(),
            });
        }
        let mut resolved = self.item(&parent)?;
        merge(&mut resolved, table);
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use toml_edit::DocumentMut;

    use super::*;

    /// Resolves the items under `[items]` of `text`, and gives the document.
    fn resolved(text: &str) -> Result<DocumentMut> {
        let mut document: DocumentMut = text.parse()?;
        let Some(Item::Table(items)) = document.get_mut("items") else {
            panic!("the text has items");
        };
        resolve("items", items)?;
        Ok(document)
    }

    fn text_of(document: &DocumentMut, path: &[&str]) -> Option<String> {
        let mut item = document.as_item();
        for key in path {
            item = item.get(key)?;
        }
        item.as_str().map(str::to_owned)
    }

    #[test]
    fn an_item_is_its_parent_with_what_it_changes_laid_over_it() {
        let document =
            resolved("[items.a]\nx = \"a\"\ny = \"a\"\n[items.b]\ninherits = \"a\"\ny = \"b\"\n")
                .unwrap();

        assert_eq!(
            text_of(&document, &["items", "b", "x"]).as_deref(),
            Some("a"),
            "kept"
        );
        assert_eq!(
            text_of(&document, &["items", "b", "y"]).as_deref(),
            Some("b"),
            "changed"
        );
        assert!(
            document["items"]["b"].get("inherits").is_none(),
            "taken out"
        );
    }

    #[test]
    fn sub_tables_merge_and_lists_and_values_are_replaced() {
        let document = resolved(
            "[items.a]\nlist = [\"a\"]\n[items.a.sub]\none = \"a\"\ntwo = \"a\"\n\
             [items.b]\ninherits = \"a\"\nlist = [\"b\"]\n[items.b.sub]\ntwo = \"b\"\n",
        )
        .unwrap();

        assert_eq!(
            text_of(&document, &["items", "b", "sub", "one"]).as_deref(),
            Some("a")
        );
        assert_eq!(
            text_of(&document, &["items", "b", "sub", "two"]).as_deref(),
            Some("b")
        );
        let list = document["items"]["b"]["list"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list.get(0).and_then(|value| value.as_str()), Some("b"));
    }

    #[test]
    fn a_parent_can_inherit_and_an_item_can_be_resolved_before_its_parent_is_met() {
        let document = resolved(
            "[items.c]\ninherits = \"b\"\n[items.b]\ninherits = \"a\"\ny = \"b\"\n\
             [items.a]\nx = \"a\"\n",
        )
        .unwrap();

        assert_eq!(
            text_of(&document, &["items", "c", "x"]).as_deref(),
            Some("a")
        );
        assert_eq!(
            text_of(&document, &["items", "c", "y"]).as_deref(),
            Some("b")
        );
    }

    #[test]
    fn an_item_that_starts_with_an_underscore_is_for_inheriting_and_is_taken_out() {
        let document = resolved(
            "[items._base]\nx = \"base\"\n[items.a]\ninherits = \"_base\"\n[items._other]\ninherits = \"_base\"\n",
        )
        .unwrap();

        assert_eq!(
            text_of(&document, &["items", "a", "x"]).as_deref(),
            Some("base")
        );
        assert!(document["items"].get("_base").is_none());
        assert!(document["items"].get("_other").is_none());
    }

    #[test]
    fn an_item_that_is_not_a_table_is_left_for_whoever_reads_it_to_refuse() {
        let document = resolved("[items]\nx = 5\n[items.a]\ny = \"a\"\n").unwrap();

        assert_eq!(document["items"]["x"].as_integer(), Some(5), "not dropped");
        assert_eq!(
            text_of(&document, &["items", "a", "y"]).as_deref(),
            Some("a")
        );
    }

    #[test]
    fn an_item_that_inherits_from_itself_or_in_a_circle_is_an_error() {
        let alone = resolved("[items.a]\ninherits = \"a\"\n");
        let circle = resolved("[items.a]\ninherits = \"b\"\n[items.b]\ninherits = \"a\"\n");

        assert!(matches!(alone, Err(Error::InheritsLoop { .. })));
        assert!(matches!(circle, Err(Error::InheritsLoop { .. })));
    }

    #[test]
    fn a_parent_that_is_not_there_or_a_parent_that_is_not_a_name_is_an_error() {
        assert!(matches!(
            resolved("[items.a]\ninherits = \"nope\"\n"),
            Err(Error::InheritsMissing { .. })
        ));
        assert!(matches!(
            resolved("[items.a]\ninherits = 3\n"),
            Err(Error::InheritsNotAName { .. })
        ));
    }
}
