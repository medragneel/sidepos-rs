//! Pure helpers behind the checkout screen: building the payment list for cash / card / split,
//! and turning a typed discount ("500" or "10%") into minor units. Kept out of the UI so they are tested.

use crate::csvio::parse_amount;
use crate::model::{Money, PaymentInput, PaymentMethod};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayMode {
    Cash,
    Card,
    Split,
}

/// `cash_tendered`: what the customer handed over (None = exact). `card`: card portion for Split.
/// Card can never be over-charged; any change comes only from cash.
pub fn build_payments(mode: PayMode, total: Money, card: Option<Money>, cash_tendered: Option<Money>) -> Result<Vec<PaymentInput>> {
    if total <= 0 {
        return Err(Error::Invalid("nothing to pay".into()));
    }
    match mode {
        PayMode::Cash => {
            let paid = cash_tendered.unwrap_or(total);
            if paid < total {
                return Err(Error::Underpaid { paid, total });
            }
            Ok(vec![PaymentInput { method: PaymentMethod::Cash, amount: paid }])
        }
        PayMode::Card => Ok(vec![PaymentInput { method: PaymentMethod::Card, amount: total }]),
        PayMode::Split => {
            let card = card.ok_or_else(|| Error::Invalid("enter the card amount".into()))?;
            if card <= 0 || card >= total {
                return Err(Error::Invalid("card amount must be more than 0 and less than the total (use Card to pay it all by card)".into()));
            }
            let remaining = total - card;
            let cash = cash_tendered.unwrap_or(remaining);
            if cash < remaining {
                return Err(Error::Underpaid { paid: card + cash, total });
            }
            Ok(vec![
                PaymentInput { method: PaymentMethod::Card, amount: card },
                PaymentInput { method: PaymentMethod::Cash, amount: cash },
            ])
        }
    }
}

/// `gross` is the line price x qty in minor units. Input is an amount (`500`, `12,50`) or a
/// percentage (`10%`, `12,5%`). Blank means no discount. The result never exceeds `gross`.
pub fn parse_discount(gross: Money, input: &str) -> std::result::Result<Money, String> {
    let t = input.trim();
    if t.is_empty() {
        return Ok(0);
    }
    let discount = if let Some(pct) = t.strip_suffix('%') {
        let p = parse_amount(pct.trim()).map_err(|e| format!("discount: {e}"))?; // percent x 100
        if p > 10_000 {
            return Err("discount cannot be more than 100%".into());
        }
        // round half up
        (gross as i128 * p as i128 + 5_000) / 10_000
    } else {
        parse_amount(t).map_err(|e| format!("discount: {e}"))? as i128
    };
    let discount = discount as i64;
    if discount > gross {
        return Err("discount is more than the line total".into());
    }
    Ok(discount)
}
