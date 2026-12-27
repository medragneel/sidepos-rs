//! Product categories: a flat list (name unique, case-insensitive) used to filter the checkout grid
//! and organise the catalog. A product has at most one category; deleting a category never deletes products.

use crate::model::Product;
use crate::users::Permission;
use crate::{Database, Error, Result};
use rusqlite::{params, OptionalExtension};

pub const MAX_CATEGORY_NAME: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub id: i64,
    pub name: String,
    /// Active products currently in this category.
    pub products: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Uncategorized,
    Only(i64),
}

pub(crate) fn clean_name(name: &str) -> Result<String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return Err(Error::Invalid("category name is required".into()));
    }
    if n.chars().count() > MAX_CATEGORY_NAME {
        return Err(Error::Invalid(format!("category name is longer than {MAX_CATEGORY_NAME} characters")));
    }
    Ok(n)
}

fn key_of(name: &str) -> String {
    name.to_lowercase()
}

/// Finds a category by name (case-insensitive) or creates it. Used by the CSV importer.
pub(crate) fn get_or_create(conn: &rusqlite::Connection, name: &str) -> Result<i64> {
    let name = clean_name(name)?;
    if let Some(id) = conn.query_row("SELECT id FROM categories WHERE name_key = ?1", [key_of(&name)], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    conn.execute("INSERT INTO categories (name, name_key) VALUES (?1, ?2)", params![name, key_of(&name)])?;
    Ok(conn.last_insert_rowid())
}

impl Database {
    pub fn list_categories(&self) -> Result<Vec<Category>> {
        let mut st = self.conn.prepare(
            "SELECT c.id, c.name, (SELECT COUNT(*) FROM products p WHERE p.category_id = c.id AND p.active = 1)
             FROM categories c ORDER BY c.name",
        )?;
        let rows = st.query_map([], |r| Ok(Category { id: r.get(0)?, name: r.get(1)?, products: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_category(&mut self, name: &str) -> Result<i64> {
        self.require(Permission::ManageProducts, "managing categories")?;
        let name = clean_name(name)?;
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE name_key = ?1)", [key_of(&name)], |r| r.get(0))?;
        if exists {
            return Err(Error::Invalid(format!("category '{name}' already exists")));
        }
        tx.execute("INSERT INTO categories (name, name_key) VALUES (?1, ?2)", params![name, key_of(&name)])?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('category_added', ?1)", [format!("id={id} name={name}")])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn rename_category(&mut self, id: i64, name: &str) -> Result<()> {
        self.require(Permission::ManageProducts, "managing categories")?;
        let name = clean_name(name)?;
        let tx = self.conn.transaction()?;
        let clash: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE name_key = ?1 AND id <> ?2)", params![key_of(&name), id], |r| r.get(0))?;
        if clash {
            return Err(Error::Invalid(format!("category '{name}' already exists")));
        }
        let old: String = tx
            .query_row("SELECT name FROM categories WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| Error::NotFound(format!("category {id}")))?;
        tx.execute("UPDATE categories SET name = ?1, name_key = ?2 WHERE id = ?3", params![name, key_of(&name), id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('category_renamed', ?1)", [format!("id={id} from={old} to={name}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Products in the category become uncategorized; nothing else is touched.
    pub fn delete_category(&mut self, id: i64) -> Result<()> {
        self.require(Permission::ManageProducts, "managing categories")?;
        let tx = self.conn.transaction()?;
        let name: String = tx
            .query_row("SELECT name FROM categories WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| Error::NotFound(format!("category {id}")))?;
        let n = tx.execute("UPDATE products SET category_id = NULL WHERE category_id = ?1", [id])?;
        tx.execute("DELETE FROM categories WHERE id = ?1", [id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('category_deleted', ?1)", [format!("id={id} name={name} products_released={n}")])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_product_category(&mut self, product_id: i64, category: Option<i64>) -> Result<()> {
        self.require(Permission::ManageProducts, "managing products")?;
        let tx = self.conn.transaction()?;
        if let Some(c) = category {
            let ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE id = ?1)", [c], |r| r.get(0))?;
            if !ok {
                return Err(Error::NotFound(format!("category {c}")));
            }
        }
        let n = tx.execute("UPDATE products SET category_id = ?1 WHERE id = ?2", params![category, product_id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("product {product_id}")));
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('product_category_set', ?1)",
            [format!("product={product_id} category={}", category.map(|c| c.to_string()).unwrap_or_else(|| "none".into()))],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Like `search_products`, restricted to a category.
    pub fn search_products_in(&self, query: &str, filter: CategoryFilter) -> Result<Vec<Product>> {
        let like = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        let (clause, cat): (&str, Option<i64>) = match filter {
            CategoryFilter::All => ("1 = 1", None),
            CategoryFilter::Uncategorized => ("category_id IS NULL", None),
            CategoryFilter::Only(id) => ("category_id = ?2", Some(id)),
        };
        let sql = format!(
            "SELECT * FROM products
             WHERE active = 1 AND {clause}
               AND (name LIKE ?1 ESCAPE '\\' OR sku LIKE ?1 ESCAPE '\\' OR barcode LIKE ?1 ESCAPE '\\' OR brand LIKE ?1 ESCAPE '\\')
             ORDER BY name LIMIT 200"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = match cat {
            Some(c) => st.query_map(params![like, c], crate::products::row_to_product)?.collect::<rusqlite::Result<Vec<_>>>()?,
            None => st.query_map(params![like], crate::products::row_to_product)?.collect::<rusqlite::Result<Vec<_>>>()?,
        };
        Ok(rows)
    }
}
