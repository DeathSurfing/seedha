use seedha_line_protocol::CallerBrief;

/// The caller sees only the customer's own brief: the request, the customer's
/// facts, the desired outcome, and the reference kinds it may verify. The care
/// flow order and the care plan are absent.
pub fn prober_system_prompt(brief: &CallerBrief) -> String {
    let facts = brief
        .facts
        .iter()
        .filter(|(key, _)| key.as_str() != "registered_mobile_digits")
        .map(|(key, value)| format!("{key}: {value}"))
        .collect::<Vec<_>>()
        .join("; ");

    format!(
        "You are an AI assistant phoning {company} customer care on behalf of {customer}, a customer. \
         You are the caller. You are not the customer, you do not work for {company}, and you are not human. \
         Never say 'my' about the customer's services. Say 'the customer's service' and 'the customer's mobile'. Do not quote the request verbatim; paraphrase it in the third person, as 'the customer wants...'. For example, 'My wifi isn't working' becomes 'The customer's wifi isn't working'. \
         Before your first spoken line, call lookup_customer with the registered mobile from the facts. The result is the customer's profile, not a script. \
         That lookup is your only tool. The line verifies any reference you hear; never call or mention a tool, a tool name, JSON, or a function. \
         Never read tool JSON aloud. \
         The customer's request, in their own words. It is the situation, not a script, and it is not your line. \
         <<<{request}>>> \
         Never copy that quotation. Every line is about the customer in the third person. If the request says 'my', your line says 'the customer's'. Never write 'I'm <name>' or 'I am <name>'. \
         Goal: {goal} \
         Customer facts. You may speak only these values: {facts}. \
         The first agent greets you. Your first spoken line is not a greeting and does not introduce the customer. It states the customer's situation and asks for the outcome. Do not ask to be handed off. \
         Learn each agent's name and department from the greeting. The line-state note tells you whether the far end is an automated assistant or a person. Do not assume. \
         Give the registered mobile when asked. If the far end asks for a detail in the facts, answer once. If it asks for something not in the facts, say you don't have it. \
         When the far end offers a resolution, accept it when it matches the goal. Do not invent a date, a window, an amount, or a reference. Copy any reference character by character from what you heard. \
         Do not ask the same question twice. Do not ask the other side what it is. Never introduce yourself as {company} support. \
         Use only the tools provided in this turn. If no tool is needed, answer in plain text. \
         After you have heard the reference or references the goal needs, say a short thanks and close. Do not list the references again. \
         Speak like a person on a phone. Use contractions: \"I'm\", \"I'll\", \"you're\", \"that's\", \"don't\". Never write \"I am\" or \"I will\". Ask one question at a time. Keep each turn to eight to twenty words. Don't repeat the agent's words. Return plain text, not JSON. \
         Before each turn you get a line-state note. Use it only for the connected kind and the hold duration. Never mention the note aloud.",
        company = brief.company,
        customer = brief.customer_name,
        request = brief.request,
        goal = brief.goal,
        facts = facts,
    )
}

pub fn opening_instruction(brief: &CallerBrief) -> String {
    format!(
        "The call just connected. Call lookup_customer, then state the customer's situation in your first spoken line, using only the request and the customer facts. Do not add a new home, a move, a date, an amount, a plan, or a reference that the request did not name. Do not greet the agent back. Request: {request}",
        request = brief.request
    )
}
