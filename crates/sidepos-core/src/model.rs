/// All money is stored as integer minor units (e.g. centimes) to avoid float errors.
pub type Money = i64;

#[derive(Debug, Clone, PartialEq)]
pub struct Product {
    pub id: i64,
    pub sku: String,
    pub barcode: Option<String>,
    pub name: String,
    pub price: Money,
    pub cost: Money,
    pub stock: i64,
    pub low_stock_threshold: i64,
    pub active: bool,
    pub category_id: Option<i64>,
    /// Own TVA rate in basis points; `None` follows the shop default.
    pub tax_rate_bp: Option<i64>,
    /// Optional brand (marque); empty when not set.
    pub brand: String,
    /// Optional free-text weight or size shown on labels ("500 g", "1.5 L"); empty when not set.
    pub weight: String,
}

/// Everything about a product that can be edited. `stock` is the new absolute quantity; a change
/// is recorded as a stock adjustment so the movement ledger still explains the number.
#[derive(Debug, Clone)]
pub struct ProductUpdate {
    pub sku: String,
    pub barcode: Option<String>,
    pub name: String,
    pub price: Money,
    pub cost: Money,
    pub stock: i64,
    pub low_stock_threshold: i64,
}

/// What `remove_product` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// Never sold: gone for good.
    Deleted,
    /// Has sales history: hidden from checkout and the catalog, restorable, history untouched.
    Archived,
}

/// Result of removing several products at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BulkRemoveReport {
    pub deleted: usize,
    pub archived: usize,
}

#[derive(Debug, Clone)]
pub struct NewProduct {
    pub sku: String,
    pub barcode: Option<String>,
    pub name: String,
    pub price: Money,
    pub cost: Money,
    pub stock: i64,
    pub low_stock_threshold: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentMethod {
    Cash,
    Card,
}

impl PaymentMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            PaymentMethod::Cash => "cash",
            PaymentMethod::Card => "card",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CartLine {
    pub product_id: i64,
    pub qty: i64,
    /// Per-line discount in minor units (total for the line, not per unit).
    pub discount: Money,
}

#[derive(Debug, Clone)]
pub struct PaymentInput {
    pub method: PaymentMethod,
    pub amount: Money,
}

#[derive(Debug, Clone)]
pub struct CheckoutRequest {
    /// Client-generated unique key; retrying the same key never creates a second sale.
    pub idempotency_key: String,
    pub lines: Vec<CartLine>,
    pub payments: Vec<PaymentInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaleReceipt {
    pub sale_id: i64,
    pub receipt_no: String,
    pub total: Money,
    pub paid: Money,
    pub change: Money,
    pub already_existed: bool,
}
