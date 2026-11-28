//! The caller's own deterministic tools. This copy is intentional: the caller
//! and care agents share no crate except `seedha-line-protocol`.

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

#[derive(Debug, Default, Clone, Copy)]
pub struct DemoTools;

impl DemoTools {
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }
        match name {
            "lookup_customer" => {
                require_customer_phone(&args)?;
                Ok(customer())
            }
            "check_complaint" => {
                require_complaint(&args)?;
                Ok(json!({
                    "complaint_id": COMPLAINT_ID,
                    "status": "open",
                    "visit": visit(),
                    "credit": credit(),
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
