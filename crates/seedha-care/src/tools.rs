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
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "run_line_test",
            "Run a diagnostic on the customer's service. Returns the result and a short diagnosis.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "run_speed_test",
            "Run a speed test on the customer's broadband line. Returns the measured speed, the plan speed, and a short diagnosis.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "check_network_status",
            "Check the mobile network status for the customer's number. Returns the signal result and a short diagnosis.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "refresh_network_profile",
            "Refresh the mobile network registration after the caller agrees. Returns the exact fix reference, the applied fix, and the recheck time. It never opens a complaint or a visit.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "fix": {"type": "string", "description": "The network fix the caller accepted"}
            }),
            &["phone", "fix"],
        ),
        tool(
            "run_data_speed_test",
            "Run a speed test on the customer's mobile data. Returns the measured data speed, the plan data, and a short diagnosis.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "apply_data_fix",
            "Apply the mobile data fix the caller accepted. Returns the exact fix reference, the fix, and the recheck time. It never opens a complaint or a visit.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "fix": {"type": "string", "description": "The data fix the caller accepted"}
            }),
            &["phone", "fix"],
        ),
        tool(
            "apply_speed_fix",
            "Apply the speed-specific fix the caller accepted. Returns the exact fix reference, the fix, and the recheck time. It never creates a complaint or a visit.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "fix": {"type": "string", "description": "The fix the caller accepted"}
            }),
            &["phone", "fix"],
        ),
        tool(
            "create_complaint",
            "Create a complaint after the caller agrees to a resolution. Returns the exact complaint ID.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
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
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "days": {"type": "integer", "description": "Credit days, when the credit is measured in days"},
                "amount": {"type": "string", "description": "Credit amount, when the credit is a fixed amount"}
            }),
            &["phone"],
        ),
        tool(
            "cancel_service",
            "Cancel the customer's service after the caller confirms. Returns the exact cancellation reference and the final bill date.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "reason": {"type": "string", "description": "Why the service is being cancelled"}
            }),
            &["phone", "reason"],
        ),
        tool(
            "create_order",
            "Create a new-service order after the caller agrees. Returns the exact order ID, installation date, and window.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "plan": {"type": "string", "description": "The plan the caller accepted"}
            }),
            &["phone", "plan"],
        ),
        tool(
            "check_complaint",
            "Check an existing complaint. Returns the exact complaint ID, its status, and the resolution date.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "check_order_status",
            "Check an existing new-connection order. Returns the exact order ID, its status, and the installation date. It never creates a new order.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "update_address",
            "Update the address on the account after the caller confirms. Returns the exact address reference and the effective date.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "address": {"type": "string", "description": "The new address the caller gave"}
            }),
            &["phone", "address"],
        ),
        tool(
            "request_port",
            "Request a mobile number port to another network. Returns the exact porting reference and porting date. It does not cancel the line.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "reason": {"type": "string", "description": "Why the caller is porting the number"}
            }),
            &["phone"],
        ),
        tool(
            "send_duplicate_bill",
            "Send a duplicate copy of a bill to the registered mobile. Returns the exact bill reference, the bill month, and the destination.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "month": {"type": "string", "description": "The bill month the caller wants"}
            }),
            &["phone", "month"],
        ),
        tool(
            "reset_app_access",
            "Reset app access for the customer. Returns the exact support reference and the reset status.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"}
            }),
            &["phone"],
        ),
        tool(
            "open_case",
            "Open a specialist case when the request is outside this desk. Returns the exact case reference, its status, and the next step.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "issue": {"type": "string", "description": "The caller's request in their own words"}
            }),
            &["phone", "issue"],
        ),
        tool(
            "change_plan",
            "Change the customer's existing plan to the plan the caller accepted. Returns the exact plan change reference, the new plan, and the effective date. It never creates a new connection.",
            json!({
                "phone": {"type": "string", "description": "The registered mobile from the known facts"},
                "plan": {"type": "string", "description": "The plan the caller accepted"}
            }),
            &["phone", "plan"],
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
            "run_speed_test" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "phone": self.fact("registered_mobile"),
                    "plan_speed": self.fact_or("plan_speed", &self.fact("plan")),
                    "speed_result": self.fact("speed_result"),
                    "diagnosis": self.fact("diagnosis"),
                }))
            }
            "check_network_status" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "phone": self.fact("registered_mobile"),
                    "signal_result": self.fact("signal_result"),
                    "levels": self.fact_or("levels", "0 bars"),
                    "diagnosis": self.fact("diagnosis"),
                    "status": "checked",
                }))
            }
            "refresh_network_profile" => {
                self.require_phone(&args)?;
                required_str(&args, "fix")?;
                Ok(json!({
                    "fix_id": self.required_fact("fix_id")?,
                    "signal_result": self.fact("signal_result"),
                    "fix": self.fact("fix"),
                    "status": "applied",
                    "recheck": self.fact_or("recheck", "Signal rechecked in 15 minutes"),
                }))
            }
            "run_data_speed_test" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "phone": self.fact("registered_mobile"),
                    "data_speed_result": self.fact("data_speed_result"),
                    "plan_data": self.fact_or("plan_data", &self.fact("plan")),
                    "diagnosis": self.fact("diagnosis"),
                }))
            }
            "apply_data_fix" => {
                self.require_phone(&args)?;
                required_str(&args, "fix")?;
                Ok(json!({
                    "fix_id": self.required_fact("fix_id")?,
                    "data_speed_result": self.fact("data_speed_result"),
                    "plan_data": self.fact_or("plan_data", &self.fact("plan")),
                    "fix": self.fact("fix"),
                    "status": "applied",
                    "recheck": self.fact_or("recheck", "Data speed rechecked in 24 hours"),
                }))
            }
            "apply_speed_fix" => {
                self.require_phone(&args)?;
                required_str(&args, "fix")?;
                Ok(json!({
                    "fix_id": self.required_fact("fix_id")?,
                    "speed_result": self.fact("speed_result"),
                    "plan_speed": self.fact_or("plan_speed", &self.fact("plan")),
                    "fix": self.fact("fix"),
                    "status": "applied",
                    "recheck": self.fact_or("recheck", "The speed will be rechecked in 24 hours"),
                }))
            }
            "create_complaint" => {
                self.require_phone(&args)?;
                let issue = required_str(&args, "issue")?;
                Ok(json!({
                    "complaint_id": self.required_fact("complaint_id")?,
                    "issue": issue,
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
                    "engineer": self.fact_or("engineer", &format!("{} engineer", self.fact("company"))),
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
                let plan = required_str(&args, "plan")?;
                Ok(json!({
                    "order_id": self.required_fact("order_id")?,
                    "plan": plan,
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
            "check_order_status" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "order_id": self.required_fact("order_id")?,
                    "status": self.fact_or("order_status", "in progress"),
                    "install_date": self.fact("install_date"),
                }))
            }
            "update_address" => {
                self.require_phone(&args)?;
                required_str(&args, "address")?;
                Ok(json!({
                    "address_id": self.required_fact("address_id")?,
                    "effective_date": self.fact("effective_date"),
                    "status": "updated",
                }))
            }
            "request_port" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "port_id": self.required_fact("port_id")?,
                    "port_date": self.fact("port_date"),
                    "status": "requested",
                }))
            }
            "send_duplicate_bill" => {
                self.require_phone(&args)?;
                required_str(&args, "month")?;
                Ok(json!({
                    "bill_id": self.required_fact("bill_id")?,
                    "bill_month": self.fact("bill_month"),
                    "sent_to": self.fact("sent_to"),
                    "status": "sent",
                }))
            }
            "reset_app_access" => {
                self.require_phone(&args)?;
                Ok(json!({
                    "ticket_id": self.required_fact("ticket_id")?,
                    "status": self.fact_or("app_status", "access reset"),
                }))
            }
            "open_case" => {
                self.require_phone(&args)?;
                let issue = required_str(&args, "issue")?;
                Ok(json!({
                    "case_id": self.required_fact("case_id")?,
                    "issue": issue,
                    "status": "open",
                    "next_step": self.fact_or("case_next_step", "A specialist will call back"),
                }))
            }
            "change_plan" => {
                self.require_phone(&args)?;
                required_str(&args, "plan")?;
                Ok(json!({
                    "plan_id": self.required_fact("plan_id")?,
                    "new_plan": self.fact("new_plan"),
                    "effective_date": self.fact("effective_date"),
                    "status": "scheduled",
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
            "run_speed_test",
            "check_network_status",
            "refresh_network_profile",
            "run_data_speed_test",
            "apply_data_fix",
            "apply_speed_fix",
            "create_complaint",
            "book_visit",
            "issue_credit",
            "cancel_service",
            "create_order",
            "check_complaint",
            "check_order_status",
            "update_address",
            "request_port",
            "send_duplicate_bill",
            "reset_app_access",
            "open_case",
            "change_plan",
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
        assert_eq!(result["plan"], "300 Mbps");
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
    fn an_open_case_returns_a_terminal_reference_and_status() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("case_id", "CASE-9000"),
            (
                "case_next_step",
                "A specialist will call back within 24 hours",
            ),
        ]);
        let result = tools
            .call(
                "open_case",
                json!({"phone": "98123 45678", "issue": "corporate VPN keeps disconnecting"}),
            )
            .expect("case");
        assert_eq!(result["case_id"], "CASE-9000");
        assert_eq!(result["status"], "open");
        assert_eq!(
            result["next_step"],
            "A specialist will call back within 24 hours"
        );
    }

    #[test]
    fn a_plan_change_returns_the_plan_reference_and_never_an_order() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("plan_id", "CHANGE-6642"),
            ("new_plan", "Airtel broadband 300 Mbps"),
            ("effective_date", "3 December 2026"),
        ]);
        let result = tools
            .call(
                "change_plan",
                json!({"phone": "98123 45678", "plan": "Airtel broadband 300 Mbps"}),
            )
            .expect("plan change");
        assert_eq!(result["plan_id"], "CHANGE-6642");
        assert_eq!(result["new_plan"], "Airtel broadband 300 Mbps");
        assert!(result.get("order_id").is_none());
    }

    #[test]
    fn the_new_request_tools_return_their_plan_reference() {
        let tools = tools(&[
            ("registered_mobile", "98123 45678"),
            ("address_id", "ADDR-3310"),
            ("port_id", "PORT-4471"),
            ("bill_id", "BILL-8820"),
            ("ticket_id", "APP-7712"),
            ("order_id", "ORDER-5521"),
        ]);
        let address = tools
            .call(
                "update_address",
                json!({"phone": "98123 45678", "address": "Whitefield"}),
            )
            .expect("address");
        assert_eq!(address["address_id"], "ADDR-3310");
        let port = tools
            .call("request_port", json!({"phone": "98123 45678"}))
            .expect("port");
        assert_eq!(port["port_id"], "PORT-4471");
        let bill = tools
            .call(
                "send_duplicate_bill",
                json!({"phone": "98123 45678", "month": "October 2026"}),
            )
            .expect("bill");
        assert_eq!(bill["bill_id"], "BILL-8820");
        let app = tools
            .call("reset_app_access", json!({"phone": "98123 45678"}))
            .expect("app");
        assert_eq!(app["ticket_id"], "APP-7712");
        let order = tools
            .call("check_order_status", json!({"phone": "98123 45678"}))
            .expect("order");
        assert_eq!(order["order_id"], "ORDER-5521");
        assert_eq!(order["status"], "in progress");
    }

    #[test]
    fn the_mobile_tools_return_their_plan_references() {
        let signal = tools(&[
            ("registered_mobile", "98123 45678"),
            ("signal_result", "no service on the mobile network"),
            (
                "diagnosis",
                "the SIM is not registered on the local network",
            ),
            (
                "fix",
                "refreshed the network registration and re-seated the SIM profile",
            ),
            ("fix_id", "AIRTEL-NET-6221"),
        ]);
        let check = signal
            .call("check_network_status", json!({"phone": "98123 45678"}))
            .expect("network check");
        assert_eq!(check["signal_result"], "no service on the mobile network");
        assert_eq!(
            check["diagnosis"],
            "the SIM is not registered on the local network"
        );
        let fix = signal
            .call(
                "refresh_network_profile",
                json!({"phone": "98123 45678", "fix": "refresh the network registration"}),
            )
            .expect("network fix");
        assert_eq!(fix["fix_id"], "AIRTEL-NET-6221");
        assert_eq!(fix["status"], "applied");
        assert!(fix.get("complaint_id").is_none());
        assert!(fix.get("visit_id").is_none());

        let data = tools(&[
            ("registered_mobile", "98123 45678"),
            ("data_speed_result", "11 Mbps on 4G"),
            ("plan_data", "2 GB/day"),
            (
                "diagnosis",
                "the data session stayed on 3G after a network change",
            ),
            (
                "fix",
                "moved the data session to 4G+ and refreshed the data profile",
            ),
            ("fix_id", "AIRTEL-DATA-5140"),
        ]);
        let test = data
            .call("run_data_speed_test", json!({"phone": "98123 45678"}))
            .expect("data speed");
        assert_eq!(test["data_speed_result"], "11 Mbps on 4G");
        assert_eq!(test["plan_data"], "2 GB/day");
        let fix = data
            .call(
                "apply_data_fix",
                json!({"phone": "98123 45678", "fix": "move the data session to 4G+"}),
            )
            .expect("data fix");
        assert_eq!(fix["fix_id"], "AIRTEL-DATA-5140");
        assert_eq!(fix["status"], "applied");
        assert!(fix.get("complaint_id").is_none());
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
