use crate::{
    Db, Product, SiteCtx,
    error::{Error, Result, invalid},
    ids::new_id,
    time,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ProductInput {
    pub sku: String,
    pub name: String,
    pub price: i64,
    pub active: Option<bool>,
}

pub async fn list(db: &Db, ctx: &SiteCtx) -> Result<Vec<Product>> {
    Ok(sqlx::query_as::<_, Product>(
        "SELECT * FROM products WHERE site_id = ? ORDER BY created_at, sku",
    )
    .bind(&ctx.site.id)
    .fetch_all(&db.read)
    .await?)
}

/// Create or update by `(site, sku)`. `active` left unset keeps the current value.
pub async fn upsert(db: &Db, ctx: &SiteCtx, input: ProductInput) -> Result<Product> {
    let sku = input.sku.trim();
    let name = input.name.trim();
    if sku.is_empty() || sku.len() > 64 {
        return Err(invalid(
            "sku",
            "invalid_sku",
            "sku must be 1 to 64 characters",
        ));
    }
    if name.is_empty() || name.len() > 200 {
        return Err(invalid(
            "name",
            "invalid_name",
            "name must be 1 to 200 characters",
        ));
    }
    if input.price < 0 {
        return Err(invalid(
            "price",
            "invalid_price",
            "price must be zero or more",
        ));
    }
    let p = sqlx::query_as::<_, Product>(
        "INSERT INTO products (id, site_id, sku, name, price, active, created_at)
         VALUES (?, ?, ?, ?, ?, COALESCE(?, 1), ?)
         ON CONFLICT (site_id, sku) DO UPDATE SET
           name = excluded.name,
           price = excluded.price,
           active = COALESCE(?, products.active)
         RETURNING *",
    )
    .bind(new_id("prd"))
    .bind(&ctx.site.id)
    .bind(sku)
    .bind(name)
    .bind(input.price)
    .bind(input.active)
    .bind(time::now())
    .bind(input.active)
    .fetch_one(&db.write)
    .await?;
    Ok(p)
}

pub async fn delete(db: &Db, ctx: &SiteCtx, id: &str) -> Result<()> {
    let r = sqlx::query("DELETE FROM products WHERE id = ? AND site_id = ?")
        .bind(id)
        .bind(&ctx.site.id)
        .execute(&db.write)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}
