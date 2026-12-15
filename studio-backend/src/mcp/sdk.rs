//! What a tool is, and the one way it reaches Studio: the REST API, as the
//! person calling it. The port itself is `studio_kit_ports::mcp` (a kit's own
//! crate registers its tools there); it is re-exported here, so core gears
//! name it as `crate::mcp::sdk` as before. What stays is the server's own
//! `instructions`, read off every gear's [`Instruction`].

pub use studio_kit_ports::mcp::*;

/// What the server says of itself after the gears' phrases.
const INSTRUCTIONS_TAIL: &str = "Every call acts as the person whose token this is, with exactly \
what they may do in the Studio portal. A project is named by `project_id`, the id in the portal's \
address of that project. Text you send is checked as you send it: nothing is read from your disk \
or your repository.";

/// The server's `instructions`: what its tools are for, as the gears
/// registered it, then how every call acts.
pub fn instructions() -> String {
    let mut found: Vec<&Instruction> = inventory::iter::<Instruction>
        .into_iter()
        .filter(|i| crate::composition::contributes(i.gear))
        .collect();
    found.sort_by_key(|i| (i.order, i.phrase));
    let phrases: Vec<&str> = found.iter().map(|i| i.phrase).collect();
    let list = match phrases.as_slice() {
        [] => return format!("Constructor Studio. {INSTRUCTIONS_TAIL}"),
        [one] => (*one).to_owned(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    };
    format!("Constructor Studio: {list}. {INSTRUCTIONS_TAIL}")
}
