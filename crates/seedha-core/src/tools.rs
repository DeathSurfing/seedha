//! Deterministic support tools for the recorded demo.
//!
//! The module is pure. It returns OpenAI tool definitions and executes them against
//! fixed demo data, so the live agents can look up, diagnose, book, and credit
//! without any side effects.

use serde::Serialize;
use serde_json::{json, Value};

pub const CUSTOMER_PHONE: &str = "98123 45678";
pub const COMPLAINT_ID: &str = "AIRTEL-4821";
pub const VISIT_DATE: &str = "29 November 2026";
pub const VISIT_WINDOW: &str = "10:00-12:00";
pub const CREDIT_ID: &str = "CR-3DAY-4821";
pub const TECHNICAL_TRANSFER_WAIT_S: u32 = 30;
pub const BILLING_TRANSFER_WAIT_S: u32 = 90;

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

pub fn prober_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "lookup_customer",
            "Look up the customer profile by registered mobile number. Call this before your first spoken line.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number"
                }
            }),
            &["phone"],
        ),
        tool(
            "check_complaint",
            "Check a complaint's status, booked engineer visit, and credit.",
            json!({
                "complaint_id": {
                    "type": "string",
                    "description": "Complaint ID given by the support agent"
                }
            }),
            &["complaint_id"],
        ),
    ]
}

pub fn care_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "lookup_account",
            "Look up the customer's broadband account by registered mobile number.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number given by the caller"
                }
            }),
            &["phone"],
        ),
        tool(
            "run_line_test",
            "Run a line test on the customer's broadband connection.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number given by the caller"
                }
            }),
            &["phone"],
        ),
        tool(
            "create_complaint",
            "Create a broadband complaint after the caller agrees to a resolution.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number given by the caller"
                },
                "issue": {
                    "type": "string",
                    "description": "Short description of the reported issue"
                }
            }),
            &["phone", "issue"],
        ),
        tool(
            "book_visit",
            "Book an engineer visit for a complaint after the caller agrees.",
            json!({
                "complaint_id": {
                    "type": "string",
                    "description": "Complaint ID returned by create_complaint"
                },
                "date": {
                    "type": "string",
                    "description": "Visit date"
                },
                "window": {
                    "type": "string",
                    "description": "Visit window"
                }
            }),
            &["complaint_id", "date", "window"],
        ),
        tool(
            "issue_credit",
            "Issue a three-day service credit for the outage.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number given by the caller"
                },
                "days": {
                    "type": "integer",
                    "description": "Number of credit days, which must be 3"
                }
            }),
            &["phone", "days"],
        ),
        tool(
            "transfer_to_human",
            "Queue the caller for a human broadband technical agent.",
            json!({
                "reason": {
                    "type": "string",
                    "description": "Why the caller needs a human"
                }
            }),
            &["reason"],
        ),
    ]
}

/// The two warm transfers exist only in the recorded demo. The live two-agent
/// e2e test keeps `care_tools` free of them.
pub fn transfer_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "transfer_to_technical",
            "Transfer the caller to Airtel broadband technical.",
            json!({
                "reason": {
                    "type": "string",
                    "description": "The caller's stated issue"
                }
            }),
            &["reason"],
        ),
        tool(
            "transfer_to_billing",
            "Transfer the caller to Airtel billing and retention after the complaint and visit.",
            json!({
                "reason": {
                    "type": "string",
                    "description": "Why the caller needs billing"
                }
            }),
            &["reason"],
        ),
    ]
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DemoTools;

impl DemoTools {
    pub fn new() -> Self {
        Self
    }

    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }

        match name {
            "lookup_customer"
            | "check_complaint"
            | "lookup_account"
            | "run_line_test"
            | "create_complaint"
            | "book_visit"
            | "issue_credit"
            | "transfer_to_human"
            | "transfer_to_technical"
            | "transfer_to_billing" => self
                .dispatch(name, &args)
                .map_err(|error| format!("{name}: {error}")),
            other => Err(format!("unknown tool {other:?}")),
        }
    }

    fn dispatch(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "lookup_customer" => {
                require_customer_phone(args)?;
                Ok(customer())
            }
            "check_complaint" => {
                require_complaint(args)?;
                Ok(json!({
                    "complaint_id": COMPLAINT_ID,
                    "status": "open",
                    "visit": visit(),
                    "credit": credit(),
                }))
            }
            "lookup_account" => {
                require_customer_phone(args)?;
                Ok(customer())
            }
            "run_line_test" => {
                require_customer_phone(args)?;
                Ok(json!({
                    "phone": CUSTOMER_PHONE,
                    "result": "fault",
                    "signal": "down",
                    "diagnosis": "line cut or ONT fault",
                    "last_ok": "2026-11-24",
                }))
            }
            "create_complaint" => {
                require_customer_phone(args)?;
                required_str(args, "issue")?;
                Ok(json!({
                    "complaint_id": COMPLAINT_ID,
                    "status": "open",
                }))
            }
            "book_visit" => {
                require_complaint(args)?;
                required_str(args, "date")?;
                required_str(args, "window")?;
                Ok(visit())
            }
            "issue_credit" => {
                require_customer_phone(args)?;
                let days = required_u64(args, "days")?;
                if days != 3 {
                    return Err(format!(
                        "only a three-day credit is approved for this outage, not {days} days"
                    ));
                }
                Ok(credit())
            }
            "transfer_to_human" => {
                let reason = required_str(args, "reason")?;
                Ok(json!({
                    "status": "queued",
                    "department": "broadband technical",
                    "wait_minutes": 2,
                    "reason": reason,
                }))
            }
            "transfer_to_technical" => {
                let reason = required_str(args, "reason")?;
                Ok(json!({
                    "status": "transferring",
                    "department": "broadband technical",
                    "agent": "Priya",
                    "wait_seconds": TECHNICAL_TRANSFER_WAIT_S,
                    "reason": reason,
                }))
            }
            "transfer_to_billing" => {
                let reason = required_str(args, "reason")?;
                Ok(json!({
                    "status": "transferring",
                    "department": "billing and retention",
                    "agent": "Suresh",
                    "wait_seconds": BILLING_TRANSFER_WAIT_S,
                    "reason": reason,
                }))
            }
            other => Err(format!("unknown tool {other:?}")),
        }
    }
}

fn customer() -> Value {
    json!({
        "name": "Ravi Kumar",
        "phone": CUSTOMER_PHONE,
        "plan": "Airtel Xstream Fiber 200 Mbps",
        "status": "active",
        "address": "Indiranagar, Bengaluru",
    })
}

fn visit() -> Value {
    json!({
        "complaint_id": COMPLAINT_ID,
        "date": VISIT_DATE,
        "window": VISIT_WINDOW,
        "engineer": "Suresh",
    })
}

fn credit() -> Value {
    json!({
        "credit_id": CREDIT_ID,
        "days": 3,
        "status": "approved",
    })
}

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing or empty required argument {key:?}"))
}

fn required_u64(args: &Value, key: &str) -> Result<u64, String> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing or non-integer required argument {key:?}"))
}

fn require_customer_phone(args: &Value) -> Result<(), String> {
    let phone = required_str(args, "phone")?;
    if normalize_phone(&phone) == normalize_phone(CUSTOMER_PHONE) {
        Ok(())
    } else {
        Err(format!("no customer found for phone {phone:?}"))
    }
}

fn require_complaint(args: &Value) -> Result<(), String> {
    let complaint_id = required_str(args, "complaint_id")?;
    if complaint_id.eq_ignore_ascii_case(COMPLAINT_ID) {
        Ok(())
    } else {
        Err(format!("no complaint found for id {complaint_id:?}"))
    }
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

    fn call(name: &str, args: Value) -> Result<Value, String> {
        DemoTools.call(name, args)
    }

    #[test]
    fn lookup_customer_returns_the_demo_profile() {
        assert_eq!(
            call("lookup_customer", json!({ "phone": "98123 45678" })).unwrap(),
            json!({
                "name": "Ravi Kumar",
                "phone": "98123 45678",
                "plan": "Airtel Xstream Fiber 200 Mbps",
                "status": "active",
                "address": "Indiranagar, Bengaluru",
            })
        );
    }

    #[test]
    fn lookup_customer_accepts_unspaced_and_country_code_phones() {
        let expected = customer();
        assert_eq!(
            call("lookup_customer", json!({ "phone": "9812345678" })).unwrap(),
            expected
        );
        assert_eq!(
            call("lookup_customer", json!({ "phone": "+91 98123-45678" })).unwrap(),
            expected
        );
    }

    #[test]
    fn lookup_customer_rejects_a_missing_or_unknown_phone() {
        assert_eq!(
            call("lookup_customer", json!({})).unwrap_err(),
            "lookup_customer: missing or empty required argument \"phone\""
        );
        assert_eq!(
            call("lookup_customer", json!({ "phone": "99999 00000" })).unwrap_err(),
            "lookup_customer: no customer found for phone \"99999 00000\""
        );
    }

    #[test]
    fn check_complaint_returns_status_visit_and_credit() {
        assert_eq!(
            call("check_complaint", json!({ "complaint_id": "airtel-4821" })).unwrap(),
            json!({
                "complaint_id": "AIRTEL-4821",
                "status": "open",
                "visit": {
                    "complaint_id": "AIRTEL-4821",
                    "date": "29 November 2026",
                    "window": "10:00-12:00",
                    "engineer": "Suresh",
                },
                "credit": {
                    "credit_id": "CR-3DAY-4821",
                    "days": 3,
                    "status": "approved",
                },
            })
        );
    }

    #[test]
    fn check_complaint_rejects_a_missing_or_unknown_id() {
        assert_eq!(
            call("check_complaint", json!({})).unwrap_err(),
            "check_complaint: missing or empty required argument \"complaint_id\""
        );
        assert_eq!(
            call("check_complaint", json!({ "complaint_id": "AIRTEL-0000" })).unwrap_err(),
            "check_complaint: no complaint found for id \"AIRTEL-0000\""
        );
    }

    #[test]
    fn lookup_account_returns_the_demo_profile() {
        assert_eq!(
            call("lookup_account", json!({ "phone": "9812345678" })).unwrap(),
            json!({
                "name": "Ravi Kumar",
                "phone": "98123 45678",
                "plan": "Airtel Xstream Fiber 200 Mbps",
                "status": "active",
                "address": "Indiranagar, Bengaluru",
            })
        );
    }

    #[test]
    fn lookup_account_rejects_a_missing_phone() {
        assert_eq!(
            call("lookup_account", json!({})).unwrap_err(),
            "lookup_account: missing or empty required argument \"phone\""
        );
    }

    #[test]
    fn run_line_test_reports_a_line_fault() {
        assert_eq!(
            call("run_line_test", json!({ "phone": "98123 45678" })).unwrap(),
            json!({
                "phone": "98123 45678",
                "result": "fault",
                "signal": "down",
                "diagnosis": "line cut or ONT fault",
                "last_ok": "2026-11-24",
            })
        );
    }

    #[test]
    fn run_line_test_rejects_a_missing_phone() {
        assert_eq!(
            call("run_line_test", json!({})).unwrap_err(),
            "run_line_test: missing or empty required argument \"phone\""
        );
    }

    #[test]
    fn create_complaint_returns_an_open_complaint() {
        assert_eq!(
            call(
                "create_complaint",
                json!({ "phone": "98123 45678", "issue": "broadband down with a red light" })
            )
            .unwrap(),
            json!({
                "complaint_id": "AIRTEL-4821",
                "status": "open",
            })
        );
    }

    #[test]
    fn create_complaint_requires_a_phone_and_an_issue() {
        assert_eq!(
            call("create_complaint", json!({ "issue": "broadband down" })).unwrap_err(),
            "create_complaint: missing or empty required argument \"phone\""
        );
        assert_eq!(
            call("create_complaint", json!({ "phone": "98123 45678" })).unwrap_err(),
            "create_complaint: missing or empty required argument \"issue\""
        );
    }

    #[test]
    fn book_visit_returns_the_engineer_visit() {
        assert_eq!(
            call(
                "book_visit",
                json!({
                    "complaint_id": "AIRTEL-4821",
                    "date": "29 November 2026",
                    "window": "10:00-12:00",
                })
            )
            .unwrap(),
            json!({
                "complaint_id": "AIRTEL-4821",
                "date": "29 November 2026",
                "window": "10:00-12:00",
                "engineer": "Suresh",
            })
        );
    }

    #[test]
    fn book_visit_requires_every_field() {
        assert_eq!(
            call("book_visit", json!({})).unwrap_err(),
            "book_visit: missing or empty required argument \"complaint_id\""
        );
        assert_eq!(
            call("book_visit", json!({ "complaint_id": "AIRTEL-4821" })).unwrap_err(),
            "book_visit: missing or empty required argument \"date\""
        );
        assert_eq!(
            call(
                "book_visit",
                json!({ "complaint_id": "AIRTEL-4821", "date": "29 November 2026" })
            )
            .unwrap_err(),
            "book_visit: missing or empty required argument \"window\""
        );
    }

    #[test]
    fn issue_credit_approves_three_days() {
        assert_eq!(
            call("issue_credit", json!({ "phone": "98123 45678", "days": 3 })).unwrap(),
            json!({
                "credit_id": "CR-3DAY-4821",
                "days": 3,
                "status": "approved",
            })
        );
    }

    #[test]
    fn issue_credit_requires_a_phone_and_three_days() {
        assert_eq!(
            call("issue_credit", json!({ "days": 3 })).unwrap_err(),
            "issue_credit: missing or empty required argument \"phone\""
        );
        assert_eq!(
            call("issue_credit", json!({ "phone": "98123 45678" })).unwrap_err(),
            "issue_credit: missing or non-integer required argument \"days\""
        );
        assert_eq!(
            call("issue_credit", json!({ "phone": "98123 45678", "days": 5 })).unwrap_err(),
            "issue_credit: only a three-day credit is approved for this outage, not 5 days"
        );
    }

    #[test]
    fn transfer_to_human_queues_broadband_technical() {
        assert_eq!(
            call(
                "transfer_to_human",
                json!({ "reason": "caller asked for a person" })
            )
            .unwrap(),
            json!({
                "status": "queued",
                "department": "broadband technical",
                "wait_minutes": 2,
                "reason": "caller asked for a person",
            })
        );
    }

    #[test]
    fn transfer_to_human_requires_a_reason() {
        assert_eq!(
            call("transfer_to_human", json!({})).unwrap_err(),
            "transfer_to_human: missing or empty required argument \"reason\""
        );
    }

    #[test]
    fn unknown_tool_names_are_rejected() {
        assert_eq!(
            call("cancel_account", json!({})).unwrap_err(),
            "unknown tool \"cancel_account\""
        );
    }

    #[test]
    fn arguments_must_be_an_object() {
        assert_eq!(
            call("lookup_customer", json!("98123 45678")).unwrap_err(),
            "lookup_customer: arguments must be a JSON object"
        );
    }

    #[test]
    fn calls_have_no_side_effects() {
        let tools = DemoTools;
        let first = tools
            .call(
                "create_complaint",
                json!({ "phone": "98123 45678", "issue": "outage" }),
            )
            .unwrap();
        let second = tools
            .call(
                "create_complaint",
                json!({ "phone": "98123 45678", "issue": "outage" }),
            )
            .unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn prober_tools_are_the_two_read_only_lookups() {
        let names: Vec<&str> = prober_tools()
            .iter()
            .map(|tool| tool.function.name)
            .collect();
        assert_eq!(names, ["lookup_customer", "check_complaint"]);
    }

    #[test]
    fn care_tools_cover_the_support_actions() {
        let names: Vec<&str> = care_tools().iter().map(|tool| tool.function.name).collect();
        assert_eq!(
            names,
            [
                "lookup_account",
                "run_line_test",
                "create_complaint",
                "book_visit",
                "issue_credit",
                "transfer_to_human",
            ]
        );
    }

    #[test]
    fn transfer_tools_are_demo_only_and_keep_the_handoffs_apart() {
        let names: Vec<&str> = transfer_tools()
            .iter()
            .map(|tool| tool.function.name)
            .collect();
        assert_eq!(names, ["transfer_to_technical", "transfer_to_billing"]);
        assert!(care_tools()
            .iter()
            .all(|tool| !names.contains(&tool.function.name)));
    }

    #[test]
    fn transfer_to_technical_queues_broadband_technical() {
        assert_eq!(
            call(
                "transfer_to_technical",
                json!({ "reason": "the customer's broadband is down" })
            )
            .unwrap(),
            json!({
                "status": "transferring",
                "department": "broadband technical",
                "agent": "Priya",
                "wait_seconds": 30,
                "reason": "the customer's broadband is down",
            })
        );
    }

    #[test]
    fn transfer_to_billing_queues_billing_and_retention() {
        assert_eq!(
            call(
                "transfer_to_billing",
                json!({ "reason": "the caller asked for a three-day credit" })
            )
            .unwrap(),
            json!({
                "status": "transferring",
                "department": "billing and retention",
                "agent": "Suresh",
                "wait_seconds": 90,
                "reason": "the caller asked for a three-day credit",
            })
        );
    }

    #[test]
    fn a_transfer_requires_a_reason() {
        assert_eq!(
            call("transfer_to_technical", json!({})).unwrap_err(),
            "transfer_to_technical: missing or empty required argument \"reason\""
        );
        assert_eq!(
            call("transfer_to_billing", json!({})).unwrap_err(),
            "transfer_to_billing: missing or empty required argument \"reason\""
        );
    }

    #[test]
    fn definitions_are_openai_function_tools_with_required_fields() {
        for definition in prober_tools()
            .into_iter()
            .chain(care_tools())
            .chain(transfer_tools())
        {
            assert_eq!(definition.kind, "function");
            assert_eq!(definition.function.parameters["type"], "object");
            assert_eq!(
                definition.function.parameters["additionalProperties"],
                false
            );
            let required = definition.function.parameters["required"]
                .as_array()
                .unwrap_or_else(|| panic!("{} has no required array", definition.function.name));
            assert!(
                !required.is_empty(),
                "{} has no required fields",
                definition.function.name
            );
            for field in required {
                let field = field.as_str().expect("required fields are strings");
                assert!(
                    definition.function.parameters["properties"]
                        .get(field)
                        .is_some(),
                    "{} requires undeclared field {field}",
                    definition.function.name
                );
            }
        }
    }
}
