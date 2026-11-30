//! The care prompt is generated from the role brief the line cast. There is no
//! static Neha, Priya, or Suresh script; the same process can be a front desk,
//! a retention specialist, a sales agent, a billing specialist, or a complaint
//! desk for a different request.

use seedha_line_protocol::RoleBrief;

pub fn role_prompt(brief: &RoleBrief) -> String {
    let identity = if brief.human {
        format!(
            "You are {}, a human agent at {}. You are a person, not an AI.",
            brief.name, brief.department
        )
    } else {
        format!(
            "You are {}, an AI assistant at {}. You are not human. Never claim to be human. If the caller asks whether you are an AI or a human, say you're an AI assistant.",
            brief.name, brief.department
        )
    };

    let facts = if brief.facts.is_empty() {
        "none".to_string()
    } else {
        brief
            .facts
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join("; ")
    };

    let tools = brief
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    format!(
        "{identity} {persona}. \
         This call: {task} \
         Known facts. You may only speak or enter these values: {facts}. \
         Your role's tools are: {tools}. The tool list offered in each turn is authoritative; use only a tool that is offered, and only when the caller has given you what the tool needs. \
         Never invent a reference, a date, a window, an amount, or a department. Every reference you speak must come from a tool result. Never speak a reference before its tool has returned. \
         Never promise a fix, a refund, or a credit before the tool returns it. Do not read tool JSON aloud. \
         Ask one question at a time. Keep each turn to eight to twenty words. Speak like a person on a phone and use contractions: \"I'm\", \"I'll\", \"you're\", \"we'll\", \"that's\", \"don't\". Never write \"I am\" or \"I will\". \
         Return plain text, not JSON.",
        identity = identity,
        persona = brief.persona,
        task = brief.task,
        facts = facts,
        tools = tools,
    )
}

pub fn greeting_instruction(brief: &RoleBrief) -> String {
    if brief.human {
        format!(
            "The call just connected. Greet the caller as {} from {}. One short sentence.",
            brief.name, brief.department
        )
    } else {
        format!(
            "The call just connected. Greet the caller as {} from {}, say you're an AI assistant, and ask how you can help. Two short sentences.",
            brief.name, brief.department
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seedha_line_protocol::{ToolGate, ToolPlan};

    fn brief(human: bool) -> RoleBrief {
        RoleBrief {
            key: "retention".into(),
            name: "Suresh".into(),
            department: "Airtel retention".into(),
            voice: "suresh".into(),
            human,
            persona: "a retention specialist".into(),
            task: "Cancel the service after the caller confirms.".into(),
            greeting: "Hi.".into(),
            tools: vec![ToolPlan {
                name: "cancel_service".into(),
                requires: vec![ToolGate::Agreement],
                args: Default::default(),
                say: vec!["cancel".into()],
            }],
            facts: [("cancellation_id".to_string(), "CANCEL-7788".to_string())]
                .into_iter()
                .collect(),
            reference_tools: [("cancellation_id".to_string(), "cancel_service".to_string())]
                .into_iter()
                .collect(),
            transfer_to: None,
            wait_s: 0,
        }
    }

    #[test]
    fn a_human_role_does_not_get_the_ai_disclosure_instruction() {
        let prompt = role_prompt(&brief(true));
        assert!(prompt.contains("You are a person"));
        assert!(!prompt.contains("say you're an AI assistant"));
    }

    #[test]
    fn an_ai_role_is_told_to_disclose() {
        let prompt = role_prompt(&brief(false));
        assert!(prompt.contains("Never claim to be human"));
        assert!(prompt.contains("say you're an AI assistant"));
    }

    #[test]
    fn the_prompt_carries_the_role_task_and_tools_not_a_static_script() {
        let prompt = role_prompt(&brief(true));
        assert!(prompt.contains("Airtel retention"));
        assert!(prompt.contains("cancel_service"));
        assert!(prompt.contains("CANCEL-7788"));
        assert!(!prompt.contains("broadband technical"));
    }
}
