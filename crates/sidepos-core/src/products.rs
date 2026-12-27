use crate::model::{BulkRemoveReport, NewProduct, Product, ProductUpdate, RemoveOutcome};
use crate::{Database, Error, Result};
use rusqlite::{params, OptionalExtension, Row};

pub(crate) fn row_to_product(r: &Row) -> rusqlite::Result<Product> {
    Ok(Product {
        id: r.get("id")?,
        sku: r.get("sku")?,
        barcode: r.get("barcode")?,
        name: r.get("name")?,
        price: r.get("price")?,
        cost: r.get("cost")?,
        stock: r.get("stock")?,
        low_stock_threshold: r.get("low_stock_threshold")?,
        active: r.get::<_, i64>("active")? != 0,
        category_id: r.get("category_id")?,
        tax_rate_bp: r.get("tax_rate_bp")?,
        brand: r.get("brand")?,
        weight: r.get("weight")?,
    })
}

impl Database {
    pub fn add_product(&mut self, p: NewProduct) -> Result<i64> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        if p.name.trim().is_empty() || p.sku.trim().is_empty() {
            return Err(Error::Invalid("name and SKU are required".into()));
        }
        let barcode = p.barcode.filter(|b| !b.trim().is_empty());
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO products (sku, barcode, name, price, cost, stock, low_stock_threshold)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![p.sku, barcode, p.name, p.price, p.cost, p.stock, p.low_stock_threshold],
        )?;
        let id = tx.last_insert_rowid();
        if p.stock != 0 {
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason) VALUES (?1, ?2, 'initial')",
                params![id, p.stock],
            )?;
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('product_added', ?1)",
            params![format!("id={id} sku={}", p.sku)],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn get_product(&self, id: i64) -> Result<Product> {
        self.conn
            .query_row("SELECT * FROM products WHERE id = ?1", [id], row_to_product)
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Error::NotFound(format!("product {id}")),
                e => e.into(),
            })
    }

    pub fn find_by_barcode(&self, code: &str) -> Result<Option<Product>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM products WHERE (barcode = ?1 OR sku = ?1) AND active = 1")?;
        let mut rows = stmt.query_map([code], row_to_product)?;
        Ok(rows.next().transpose()?)
    }

    /// Search by name/SKU/barcode substring. Empty query lists everything.
    pub fn search_products(&self, query: &str) -> Result<Vec<Product>> {
        let like = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        let mut stmt = self.conn.prepare(
            "SELECT * FROM products
             WHERE active = 1 AND (name LIKE ?1 ESCAPE '\\' OR sku LIKE ?1 ESCAPE '\\' OR barcode LIKE ?1 ESCAPE '\\' OR brand LIKE ?1 ESCAPE '\\')
             ORDER BY name LIMIT 200",
        )?;
        let rows = stmt.query_map([like], row_to_product)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Sets a product's brand and weight (blank clears). Does nothing, and logs nothing, if unchanged.
    pub fn set_product_details(&mut self, product_id: i64, brand: &str, weight: &str) -> Result<()> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        let (brand, weight) = (brand.trim(), weight.trim());
        if brand.chars().count() > 60 {
            return Err(Error::Invalid("the brand must be at most 60 characters".into()));
        }
        if weight.chars().count() > 30 {
            return Err(Error::Invalid("the weight must be at most 30 characters".into()));
        }
        let tx = self.conn.transaction()?;
        let old: (String, String) = tx
            .query_row("SELECT brand, weight FROM products WHERE id = ?1", [product_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("product {product_id}")))?;
        if old.0 == brand && old.1 == weight {
            return Ok(());
        }
        tx.execute("UPDATE products SET brand = ?1, weight = ?2 WHERE id = ?3", params![brand, weight, product_id])?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('product_details_set', ?1)",
            [format!("product={product_id} brand={brand} weight={weight}")],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Distinct non-empty brands of all products, alphabetical.
    pub fn list_brands(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT brand FROM products WHERE brand <> '' ORDER BY brand COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn low_stock(&self) -> Result<Vec<Product>> {
        let mut stmt = self.conn.prepare(
            "SELECT * FROM products WHERE active = 1 AND stock <= low_stock_threshold ORDER BY stock",
        )?;
        let rows = stmt.query_map([], row_to_product)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Manual stock correction; recorded as a movement so the ledger always explains `stock`.
    pub fn adjust_stock(&mut self, product_id: i64, delta: i64) -> Result<()> {
        self.require(crate::users::Permission::ManageProducts, "adjusting stock")?;
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE products SET stock = stock + ?1 WHERE id = ?2", params![delta, product_id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("product {product_id}")));
        }
        tx.execute(
            "INSERT INTO stock_movements (product_id, delta, reason) VALUES (?1, ?2, 'adjustment')",
            params![product_id, delta],
        )?;
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('stock_adjusted', ?1)",
            params![format!("product={product_id} delta={delta}")],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// All products by name. Archived ones are included only when asked for (they come last).
    pub fn list_products(&self, include_archived: bool) -> Result<Vec<Product>> {
        let mut st = self.conn.prepare(
            "SELECT * FROM products WHERE (?1 OR active = 1) ORDER BY active DESC, name, sku",
        )?;
        let rows = st.query_map([include_archived], row_to_product)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Edits a product in one transaction. Past sales are unaffected (they keep their own snapshot
    /// of name, price and cost). Changing `stock` writes an adjustment movement.
    pub fn update_product(&mut self, id: i64, u: ProductUpdate) -> Result<()> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        let (sku, name) = (u.sku.trim().to_string(), u.name.trim().to_string());
        if sku.is_empty() || name.is_empty() {
            return Err(Error::Invalid("name and SKU are required".into()));
        }
        if u.price < 0 || u.cost < 0 || u.low_stock_threshold < 0 || u.stock < 0 {
            return Err(Error::Invalid("price, cost, stock and the low-stock level cannot be negative".into()));
        }
        let barcode = u.barcode.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
        let tx = self.conn.transaction()?;
        let old = tx
            .query_row("SELECT * FROM products WHERE id = ?1", [id], row_to_product)
            .map_err(|_| Error::NotFound(format!("product {id}")))?;
        let taken = |col: &str, v: &str| -> Result<Option<String>> {
            Ok(tx
                .query_row(&format!("SELECT name FROM products WHERE {col} = ?1 AND id <> ?2"), params![v, id], |r| r.get(0))
                .ok())
        };
        if let Some(other) = taken("sku", &sku)? {
            return Err(Error::Invalid(format!("SKU '{sku}' is already used by '{other}'")));
        }
        if let Some(b) = &barcode {
            if let Some(other) = taken("barcode", b)? {
                return Err(Error::Invalid(format!("barcode {b} is already used by '{other}'")));
            }
        }
        let mut changes: Vec<String> = vec![];
        let mut note = |label: &str, a: String, b: String| if a != b { changes.push(format!("{label} {a}->{b}")) };
        note("name", old.name.clone(), name.clone());
        note("sku", old.sku.clone(), sku.clone());
        note("barcode", old.barcode.clone().unwrap_or_default(), barcode.clone().unwrap_or_default());
        note("price", old.price.to_string(), u.price.to_string());
        note("cost", old.cost.to_string(), u.cost.to_string());
        note("low", old.low_stock_threshold.to_string(), u.low_stock_threshold.to_string());
        note("stock", old.stock.to_string(), u.stock.to_string());
        if changes.is_empty() {
            return Ok(());
        }
        tx.execute(
            "UPDATE products SET sku=?1, barcode=?2, name=?3, price=?4, cost=?5, low_stock_threshold=?6, stock=?7 WHERE id=?8",
            params![sku, barcode, name, u.price, u.cost, u.low_stock_threshold, u.stock, id],
        )?;
        if u.stock != old.stock {
            tx.execute(
                "INSERT INTO stock_movements (product_id, delta, reason) VALUES (?1, ?2, 'adjustment')",
                params![id, u.stock - old.stock],
            )?;
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('product_updated', ?1)",
            [format!("id={id} {}", changes.join(" "))],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Removes a product from use. A product that was never sold is deleted; one with sales history is
    /// archived instead so receipts, reports and refunds keep working.
    pub fn remove_product(&mut self, id: i64) -> Result<RemoveOutcome> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        let tx = self.conn.transaction()?;
        let outcome = remove_in_tx(&tx, id)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Removes many products in one transaction with the same rule as `remove_product` for each.
    /// All or nothing: if any id does not exist, nothing is changed.
    pub fn remove_products(&mut self, ids: &[i64]) -> Result<BulkRemoveReport> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Err(Error::Invalid("select at least one product".into()));
        }
        let tx = self.conn.transaction()?;
        let mut report = BulkRemoveReport::default();
        for id in &ids {
            match remove_in_tx(&tx, *id)? {
                RemoveOutcome::Deleted => report.deleted += 1,
                RemoveOutcome::Archived => report.archived += 1,
            }
        }
        tx.execute(
            "INSERT INTO audit_log (action, detail) VALUES ('products_bulk_removed', ?1)",
            [format!("deleted={} archived={}", report.deleted, report.archived)],
        )?;
        tx.commit()?;
        Ok(report)
    }

    /// Un-archives many products at once; ids that are not archived are skipped. Returns how many were restored.
    pub fn restore_products(&mut self, ids: &[i64]) -> Result<usize> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        if ids.is_empty() {
            return Err(Error::Invalid("select at least one product".into()));
        }
        let tx = self.conn.transaction()?;
        let mut n = 0;
        for id in ids {
            let changed = tx.execute("UPDATE products SET active = 1 WHERE id = ?1 AND active = 0", [id])?;
            if changed > 0 {
                tx.execute("INSERT INTO audit_log (action, detail) VALUES ('product_restored', ?1)", [format!("id={id}")])?;
                n += changed;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    pub fn restore_product(&mut self, id: i64) -> Result<()> {
        self.require(crate::users::Permission::ManageProducts, "managing products")?;
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE products SET active = 1 WHERE id = ?1 AND active = 0", [id])?;
        if n == 0 {
            return Err(Error::Invalid("product is not archived".into()));
        }
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('product_restored', ?1)", [format!("id={id}")])?;
        tx.commit()?;
        Ok(())
    }
}

fn remove_in_tx(tx: &rusqlite::Transaction, id: i64) -> Result<RemoveOutcome> {
    let (sku, name): (String, String) = tx
        .query_row("SELECT sku, name FROM products WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| Error::NotFound(format!("product {id}")))?;
    let sold: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sale_items WHERE product_id = ?1)", [id], |r| r.get(0))?;
    if sold {
        tx.execute("UPDATE products SET active = 0 WHERE id = ?1", [id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('product_archived', ?1)", [format!("id={id} sku={sku} name={name}")])?;
        Ok(RemoveOutcome::Archived)
    } else {
        // Only its own opening/adjustment movements can exist (no sale ever touched it).
        tx.execute("DELETE FROM stock_movements WHERE product_id = ?1", [id])?;
        tx.execute("DELETE FROM products WHERE id = ?1", [id])?;
        tx.execute("INSERT INTO audit_log (action, detail) VALUES ('product_deleted', ?1)", [format!("id={id} sku={sku} name={name}")])?;
        Ok(RemoveOutcome::Deleted)
    }
}
