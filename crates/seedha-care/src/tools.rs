//! The care agent's deterministic tools. This copy is intentional: the caller
//! and care agents share no crate except `seedha-line-protocol`.
//!
//! The tools are generic capabilities. The role brief supplies the facts that
//! make a result specific to the current request, so the same tool serves a
//! broadband outage, a cancellation, a new connection, or a billing dispute.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub function: FunctionDefinition,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FunctionDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

fn tool(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> ToolDefinition {
    ToolDefinition {
        kind: "function",
        function: FunctionDefinition {
            name,
            description,
            parameters: json!({
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            }),
        },
    }
}

pub fn tool_registry() -> Vec<ToolDefinition> {
    vec![
        tool(
            "lookup_account",
            "Look up the customer's account by registered mobile number. Returns the plan, address, and account status.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"}
            }),
            &["phone"],
        ),
        tool(
            "run_line_test",
            "Run a diagnostic on the customer's service. Returns the result and a short diagnosis.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"}
            }),
            &["phone"],
        ),
        tool(
            "create_complaint",
            "Create a complaint after the caller agrees to a resolution. Returns the exact complaint ID.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"},
                "issue": {"type": "string", "description": "Short description of the reported issue"}
            }),
            &["phone", "issue"],
        ),
        tool(
            "book_visit",
            "Book an engineer visit after the caller agrees. Returns the exact visit reference, date, and window.",
            json!({
                "date": {"type": "string", "description": "Visit date"},
                "window": {"type": "string", "description": "Visit window"}
            }),
            &["date", "window"],
        ),
        tool(
            "issue_credit",
            "Issue a credit after the caller asks for one. Returns the exact credit reference and amount.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"},
                "days": {"type": "integer", "description": "Credit days, when the credit is measured in days"},
                "amount": {"type": "string", "description": "Credit amount, when the credit is a fixed amount"}
            }),
            &["phone"],
        ),
        tool(
            "cancel_service",
            "Cancel the customer's service after the caller confirms. Returns the exact cancellation reference and the final bill date.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"},
                "reason": {"type": "string", "description": "Why the service is being cancelled"}
            }),
            &["phone", "reason"],
        ),
        tool(
            "create_order",
            "Create a new-service order after the caller agrees. Returns the exact order ID, installation date, and window.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"},
                "plan": {"type": "string", "description": "The plan the caller accepted"}
            }),
            &["phone", "plan"],
        ),
        tool(
            "check_complaint",
            "Check an existing complaint. Returns the exact complaint ID, its status, and the resolution date.",
            json!({
                "phone": {"type": "string", "description": "Registered mobile number given by the caller"}
            }),
            &["phone"],
        ),
        tool(
            "transfer",
            "Transfer the caller to the named department. Use the department named in your task.",
            json!({
                "department": {"type": "string", "description": "The department the caller needs"},
                "reason": {"type": "string", "description": "Why the caller needs that department"}
            }),
            &["department", "reason"],
        ),
    ]
}

pub fn definition(name: &str) -> Option<ToolDefinition> {
    tool_registry()
        .into_iter()
        .find(|definition| definition.function.name == name)
}

#[derive(Debug, Clone, Default)]
pub struct DemoTools {
    pub facts: BTreeMap<String, String>,
}

impl DemoTools {
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }
        match name {
            "lookup_account" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "name": self.fact("customer_name"),
                    "phone": self.fact("registered_mobile"),
                    "plan": self.fact("plan"),
                    "status": self.fact("status"),
                    "address": self.fact("address"),
                }))
            }
            "run_line_test" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "phone": self.fact("registered_mobile"),
                    "result": self.fact("line_result"),
                    "signal": self.fact("line_result"),
                    "diagnosis": self.fact("diagnosis"),
                    "last_ok": self.fact_or("last_ok", "2026-11-24"),
                }))
            }
            "create_complaint" => {
                self.require_phone(&args)?;
                required_str(&args, "issue")?;
                Ok(json!({
                    "complaint_id": self.required_fact("complaint_id")?,
                    "status": "open",
                }))
            }
            "book_visit" => {
                required_str(&args, "date")?;
                required_str(&args, "window")?;
                Ok(json!({
                    "visit_id": self.required_fact("visit_id")?,
                    "complaint_id": self.fact_or("complaint_id", ""),
                    "date": self.fact("visit_date"),
                    "window": self.fact("visit_window"),
                    "engineer": self.fact_or("engineer", "Airtel engineer"),
                }))
            }
            "issue_credit" => {
                self.require_phone(&args)?;
                let days = args.get("days").and_then(Value::as_u64);
                let amount = args.get("amount").and_then(Value::as_str);
                if days.is_none() && amount.is_none() {
                    return Err("issue_credit needs a day count or an amount".into());
                }
                Ok(json!({
                    "credit_id": self.required_fact("credit_id")?,
                    "credit_amount": self.fact_or(
                        "credit_amount",
                        &days.map(|days| format!("{days}-day credit")).unwrap_or_default(),
                    ),
                    "status": "approved",
                }))
            }
            "cancel_service" => {
                self.require_phone(&args)?;
                required_str(&args, "reason")?;
                Ok(json!({
                    "cancellation_id": self.required_fact("cancellation_id")?,
                    "final_bill_date": self.fact("final_bill_date"),
                    "fee": self.fact_or("cancellation_fee", "nil"),
                    "status": "cancelled",
                }))
            }
            "create_order" => {
                self.require_phone(&args)?;
                required_str(&args, "plan")?;
                Ok(json!({
                    "order_id": self.required_fact("order_id")?,
                    "install_date": self.fact("install_date"),
                    "install_window": self.fact("install_window"),
                    "status": "confirmed",
                }))
            }
            "check_complaint" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "complaint_id": self.required_fact("complaint_id")?,
                    "status": self.fact_or("complaint_status", "open"),
                    "resolved_on": self.fact_or("resolved_on", "pending"),
                }))
            }
            "transfer" => {
                let department = required_str(&args, "department")?;
                let reason = required_str(&args, "reason")?;
                Ok(json!({
                    "status": "transferring",
                    "department": department,
                    "reason": reason,
                }))
            }
            other => Err(format!("unknown tool {other:?}")),
        }
    }

    fn fact(&self, key: &str) -> String {
        self.facts.get(key).cloned().unwrap_or_default()
    }

    fn fact_or(&self, key: &str, default: &str) -> String {
        self.facts
            .get(key)
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_else(|| default.to_string())
    }

    fn required_fact(&self, key: &str) -> Result<String, String> {
        self.facts
            .get(key)
            .filter(|value| !value.is_empty())
            .cloned()
            .ok_or_else(|| format!("the plan has no {key}"))
    }

    fn require_phone(&self, args: &Value) -> Result<(), String> {
        let phone = required_str(args, "phone")?;
        if normalize_phone(&phone) == normalize_phone(&self.fact("registered_mobile")) {
            Ok(())
        } else {
            Err(format!("no customer found for phone {phone:?}"))
        }
    }
}

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing or empty required argument {key:?}"))
}

fn normalize_phone(input: &str) -> String {
    let digits: String = input.chars().filter(char::is_ascii_digit).collect();
    match digits.strip_prefix("91") {
        Some(rest) if rest.len() == 10 => rest.to_string(),
        _ => digits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(facts: &[(&str, &str)]) -> DemoTools {
        DemoTools {
            facts: facts
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        }
    }

    fn broadband() -> DemoTools {
        tools(&[
            ("customer_name", "Ravi Kumar"),
            ("registered_mobile", "98123 45678"),
            ("plan", "Airtel Xstream Fiber 200 Mbps"),
            ("status", "active"),
            ("address", "Indiranagar, Bengaluru"),
            ("complaint_id", "AIRTEL-4821"),
            ("visit_id", "VISIT-4821"),
            ("visit_date", "29 November 2026"),
            ("visit_window", "10:00-12:00"),
            ("credit_id", "CR-3DAY-4821"),
            ("line_result", "fault"),
            ("diagnosis", "line cut"),
        ])
    }

    #[test]
    fn the_registry_has_every_tool_the_plans_name() {
        for name in [
            "lookup_account",
            "run_line_test",
            "create_complaint",
            "book_visit",
            "issue_credit",
            "cancel_service",
            "create_order",
            "check_complaint",
            "transfer",
        ] {
            assert!(
                definition(name).is_some(),
                "{name} is missing from the registry"
            );
        }
    }

    #[test]
    fn a_cancellation_returns_the_plan_reference() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("cancellation_id", "CANCEL-7788"),
            ("final_bill_date", "15 December 2026"),
            ("cancellation_fee", "nil"),
        ]);
        let result = tools
            .call(
                "cancel_service",
                json!({"phone": "98123 45678", "reason": "moving out"}),
            )
            .expect("cancellation");
        assert_eq!(result["cancellation_id"], "CANCEL-7788");
        assert_eq!(result["final_bill_date"], "15 December 2026");
    }

    #[test]
    fn a_new_order_returns_the_plan_reference() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("order_id", "ORDER-5521"),
            ("install_date", "2 December 2026"),
            ("install_window", "10:00-12:00"),
        ]);
        let result = tools
            .call(
                "create_order",
                json!({"phone": "98123 45678", "plan": "300 Mbps"}),
            )
            .expect("order");
        assert_eq!(result["order_id"], "ORDER-5521");
        assert_eq!(result["install_window"], "10:00-12:00");
    }

    #[test]
    fn a_credit_carries_the_amount_or_the_day_count() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("credit_id", "CREDIT-9911"),
            ("credit_amount", "450 rupees"),
        ]);
        let result = tools
            .call(
                "issue_credit",
                json!({"phone": "98123 45678", "amount": "450"}),
            )
            .expect("credit");
        assert_eq!(result["credit_id"], "CREDIT-9911");
        assert_eq!(result["credit_amount"], "450 rupees");

        let broadband = broadband();
        let result = broadband
            .call("issue_credit", json!({"phone": "98123 45678", "days": 3}))
            .expect("credit");
        assert_eq!(result["credit_amount"], "3-day credit");
    }

    #[test]
    fn a_phone_the_customer_did_not_give_is_rejected() {
        let error = broadband()
            .call("lookup_account", json!({"phone": "90000 00000"}))
            .expect_err("wrong phone");
        assert!(error.contains("no customer"));
    }

    #[test]
    fn a_missing_plan_fact_is_an_error_not_an_invented_value() {
        let error = tools(&[("registered_mobile", "98123 45678")])
            .call(
                "create_complaint",
                json!({"phone": "98123 45678", "issue": "down"}),
            )
            .expect_err("missing complaint id");
        assert!(error.contains("complaint_id"));
    }
}
