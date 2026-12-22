use crate::models::transaction::Transaction;
use crate::parsers::cams;
use crate::parsers::classify::TransactionType;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

fn to_f64(value: Decimal) -> Result<f64, String> {
    value
        .to_f64()
        .ok_or_else(|| format!("Cannot convert decimal: {value}"))
}

fn map_type(kind: TransactionType) -> Result<&'static str, String> {
    use TransactionType::*;

    match kind {
        PURCHASE => Ok("Purchase"),
        PURCHASE_SIP => Ok("SIP"),
        REDEMPTION => Ok("Redemption"),
        SWITCH_IN | SWITCH_IN_MERGER => Ok("Switch-In"),
        SWITCH_OUT | SWITCH_OUT_MERGER => Ok("Switch-Out"),
        DIVIDEND_REINVEST => Ok("Dividend-Reinvest"),
        DIVIDEND_PAYOUT => Ok("DIVIDEND"),
        BONUS => Ok("Bonus"),
        SEGREGATION => Ok("Segregation"),
        GIFT_IN => Ok("Gift-In"),
        GIFT_OUT => Ok("Gift-Out"),
        TRANSMISSION_IN => Ok("Transmission-In"),
        TRANSMISSION_OUT => Ok("Transmission-Out"),
        REVERSAL => Ok("Reversal"),

        // These require separate handling, not generic financial imports.
        STT_TAX | STAMP_DUTY_TAX | TDS_TAX | MISC | UNKNOWN => {
            Err(format!("Unsupported transaction type: {kind:?}"))
        }
    }
}

pub fn parse_cams_pdf(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Result<Vec<Transaction>, String> {
    let report = cams::parse_cams_pdf(pdf_bytes, password)?;

    if !report.issues.is_empty() {
        return Err(format!(
            "CAMS parser reported {} issues. First: {:?}",
            report.issues.len(),
            report.issues.first()
        ));
    }

    let mut transactions = Vec::new();

    for scheme in report.schemes {
        if scheme.folio.trim().is_empty() || scheme.isin.trim().is_empty() {
            return Err(format!("Missing folio or ISIN for scheme {}", scheme.name));
        }

        for row in scheme.transactions {
            if row.tds != Decimal::ZERO {
                return Err(format!(
                    "TDS-bearing transaction requires dedicated model: {}",
                    row.description
                ));
            }
            let units = row
                .units
                .ok_or_else(|| format!("Missing units: {}", row.description))?;

            let amount = row
                .amount
                .ok_or_else(|| format!("Missing amount: {}", row.description))?;

            let nav = row.nav.unwrap_or(Decimal::ZERO);
            if units == Decimal::ZERO && row.transaction_type != TransactionType::DIVIDEND_PAYOUT {
                return Err(format!(
                    "Zero-unit event needs explicit handling: {}",
                    row.description
                ));
            }
            if units != Decimal::ZERO && nav <= Decimal::ZERO {
                return Err(format!("Missing/invalid NAV: {}", row.description));
            }

            let date = NaiveDate::parse_from_str(&row.date, "%d-%b-%Y")
                .map_err(|e| format!("Invalid transaction date {}: {e}", row.date))?
                .format("%Y-%m-%d")
                .to_string();

            let tx_type = map_type(row.transaction_type)?;

            let (gross, net) = if units > Decimal::ZERO {
                (amount + row.stamp_duty, amount)
            } else if units < Decimal::ZERO {
                (
                    amount,
                    if amount < Decimal::ZERO {
                        amount + row.stt
                    } else {
                        amount - row.stt
                    },
                )
            } else {
                (amount, amount)
            };
            transactions.push(Transaction {
                folio: scheme.folio.clone(),
                isin: scheme.isin.clone(),
                fund_name: scheme.name.clone(),
                tx_date: date,
                tx_type: tx_type.to_string(),
                description: row.description,

                units: to_f64(units)?,
                nav: to_f64(nav)?,

                gross_amount: to_f64(gross)?,

                // Charges must be extracted and attached before
                // this adapter can safely import the transaction.
                stamp_duty: to_f64(row.stamp_duty)?,
                stt: to_f64(row.stt)?,

                net_amount: to_f64(net)?,

                balance_units: row.balance.map(to_f64).transpose()?,
            });
        }
    }

    if transactions.is_empty() {
        return Err("No CAMS transactions extracted".into());
    }

    Ok(transactions)
}
