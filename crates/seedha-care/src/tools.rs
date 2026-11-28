//! The care agent's own deterministic tools. This copy is intentional: the
//! caller and care agents share no crate except `seedha-line-protocol`.

use serde::Serialize;
use serde_json::{json, Value};

pub const CUSTOMER_PHONE: &str = "98123 45678";
pub const COMPLAINT_ID: &str = "AIRTEL-4821";
pub const VISIT_DATE: &str = "29 November 2026";
pub const VISIT_WINDOW: &str = "10:00-12:00";
pub const CREDIT_ID: &str = "CR-3DAY-4821";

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
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }
        match name {
            "lookup_account" => {
                require_customer_phone(&args)?;
                Ok(customer())
            }
            "run_line_test" => {
                require_customer_phone(&args)?;
                Ok(json!({
                    "phone": CUSTOMER_PHONE,
                    "result": "fault",
                    "signal": "down",
                    "diagnosis": "line cut or ONT fault",
                    "last_ok": "2026-11-24",
                }))
            }
            "create_complaint" => {
                require_customer_phone(&args)?;
                required_str(&args, "issue")?;
                Ok(json!({
                    "complaint_id": COMPLAINT_ID,
                    "status": "open",
                }))
            }
            "book_visit" => {
                require_complaint(&args)?;
                required_str(&args, "date")?;
                required_str(&args, "window")?;
                Ok(visit())
            }
            "issue_credit" => {
                require_customer_phone(&args)?;
                let days = required_u64(&args, "days")?;
                if days != 3 {
                    return Err(format!(
                        "only a three-day credit is approved for this outage, not {days} days"
                    ));
                }
                Ok(credit())
            }
            "transfer_to_human" => {
                let reason = required_str(&args, "reason")?;
                Ok(json!({
                    "status": "queued",
                    "department": "broadband technical",
                    "wait_minutes": 2,
                    "reason": reason,
                }))
            }
            "transfer_to_technical" => {
                let reason = required_str(&args, "reason")?;
                Ok(json!({
                    "status": "transferring",
                    "department": "broadband technical",
                    "agent": "Priya",
                    "wait_seconds": 30,
                    "reason": reason,
                }))
            }
            "transfer_to_billing" => {
                let reason = required_str(&args, "reason")?;
                Ok(json!({
                    "status": "transferring",
                    "department": "billing and retention",
                    "agent": "Suresh",
                    "wait_seconds": 90,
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
