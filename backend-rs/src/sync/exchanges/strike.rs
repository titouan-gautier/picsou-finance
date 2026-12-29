//! Read-only Strike balances. The current balance excludes BTC held in Stacks.
use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;
use rust_decimal::Decimal;
use serde::Deserialize;

use super::model::{ExchangeCredentials, ExchangePosition, ExchangeType};
use super::port::{ExchangePort, FetchError, checked_quantity_sum, invalid_response};
use crate::AppState;
use crate::native_sidecars::common::read_capped_bytes;

pub struct Strike<'a>(pub &'a AppState);

#[derive(Deserialize)]
struct Balance {
    currency: String,
    current: String,
    #[serde(default)]
    stacks: Vec<Stack>,
}

#[derive(Deserialize)]
struct Stack {
    amount: String,
}

fn invalid() -> FetchError {
    invalid_response(
        ExchangeType::Strike,
        "Check the balance data and try again.",
    )
}

fn amount(value: &str) -> Result<Decimal, FetchError> {
    Decimal::from_str_exact(value).map_err(|_| invalid())
}

impl Strike<'_> {
    async fn balances(
        &self,
        credentials: &ExchangeCredentials,
    ) -> Result<Vec<Balance>, FetchError> {
        let base = self.0.config.strike_base_url.trim_end_matches('/');
        let response = self
            .0
            .sync
            .exchanges
            .direct_http
            .get(format!("{base}/v1/balances"))
            .bearer_auth(&credentials.api_key)
            .send()
            .await
            .map_err(|_| FetchError::Sync("Could not reach Strike. Please try again.".into()))?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(FetchError::Sync(
                "Strike rejected the API key. Check that it has the partner.balances.read permission.".into(),
            )),
            429 => return Err(FetchError::Sync("Strike rate-limited the sync. Please try again later.".into())),
            status => return Err(FetchError::Sync(format!("Strike returned HTTP {status}."))),
        }
        let bytes = read_capped_bytes(response, 1024 * 1024)
            .await
            .map_err(|_| invalid())?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }
}

#[async_trait]
impl ExchangePort for Strike<'_> {
    fn requires_api_secret(&self) -> bool {
        false
    }

    async fn test_connection(&self, credentials: &ExchangeCredentials) -> Result<bool, FetchError> {
        self.balances(credentials).await.map(|_| true)
    }

    async fn fetch_positions(
        &self,
        credentials: &ExchangeCredentials,
    ) -> Result<Vec<ExchangePosition>, FetchError> {
        let mut totals = BTreeMap::new();
        let mut seen = HashSet::new();
        for row in self.balances(credentials).await? {
            if !seen.insert(row.currency.clone())
                || (!row.stacks.is_empty() && row.currency != "BTC")
            {
                return Err(invalid());
            }
            let mut quantity = amount(&row.current)?;
            for stack in row.stacks {
                quantity =
                    checked_quantity_sum(ExchangeType::Strike, quantity, amount(&stack.amount)?)?;
            }
            if quantity.is_zero() {
                continue;
            }
            // The exchange portfolio prices crypto tickers and EUR, never fiat symbols as coins.
            let symbol = match row.currency.as_str() {
                "BTC" | "USDT" | "EUR" => row.currency,
                "USD" | "GBP" | "AUD" => {
                    let rate = self
                        .0
                        .ledger
                        .prices
                        .fx_rate_eur(&row.currency)
                        .await
                        .filter(|rate| *rate > Decimal::ZERO)
                        .ok_or_else(|| {
                            FetchError::Sync(
                                "No EUR conversion rate for a Strike cash balance.".into(),
                            )
                        })?;
                    quantity = quantity.checked_mul(rate).ok_or_else(invalid)?;
                    "EUR".to_owned()
                }
                _ => return Err(invalid()),
            };
            let total = totals.entry(symbol).or_insert(Decimal::ZERO);
            *total = checked_quantity_sum(ExchangeType::Strike, *total, quantity)?;
        }
        Ok(totals
            .into_iter()
            .map(|(symbol, quantity)| ExchangePosition::spot(symbol, quantity))
            .collect())
    }
}
