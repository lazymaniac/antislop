/// Comfortably below common ARG_MAX limits.
pub(crate) const ARGUMENT_BUDGET: usize = 64 * 1024;

/// Splits arguments so that each command line stays within `budget` bytes. An argument that
/// exceeds it on its own gets a batch to itself.
pub(crate) fn argument_batches<T: AsRef<str>>(
    arguments: &[T],
    fixed_bytes: usize,
    budget: usize,
) -> Vec<&[T]> {
    let mut batches = Vec::new();
    let mut start = 0;
    let mut bytes = fixed_bytes;
    for (index, argument) in arguments.iter().enumerate() {
        let cost = argument.as_ref().len() + 1;
        if index > start && bytes + cost > budget {
            batches.push(&arguments[start..index]);
            start = index;
            bytes = fixed_bytes;
        }
        bytes += cost;
    }
    if start < arguments.len() {
        batches.push(&arguments[start..]);
    }
    batches
}
