//! The rule that places a stored message in a thread.

/// Returns the subject with reply and forward prefixes removed, for thread matching.
///
/// Leading `Re:`, `Fwd:` and `Fw:` prefixes are removed in any case and
/// repetition, whitespace runs become one space and the result is lowercase.
#[must_use]
pub fn base_subject(subject: &str) -> String {
    let mut rest = subject.trim_start();
    while let Some(stripped) = strip_prefix(rest) {
        rest = stripped.trim_start();
    }
    rest.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Reply and forward prefixes written by common mail clients.
const PREFIXES: [&str; 3] = ["re:", "fwd:", "fw:"];

fn strip_prefix(subject: &str) -> Option<&str> {
    PREFIXES.iter().find_map(|prefix| {
        subject
            .get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .map(|_| &subject[prefix.len()..])
    })
}

#[cfg(test)]
mod tests {
    use super::base_subject;

    #[test]
    fn replies_and_forwards_share_the_original_base_subject() {
        let original = base_subject("Quarterly  plan");
        for reply in [
            "Re: Quarterly plan",
            "RE: re:Quarterly plan",
            "Fwd: Re:  quarterly plan ",
            "fw: Quarterly plan",
        ] {
            assert_eq!(base_subject(reply), original, "{reply}");
        }
    }

    #[test]
    fn a_prefix_inside_the_subject_is_kept() {
        assert_ne!(base_subject("Plan re: budget"), base_subject("Plan budget"));
        assert_ne!(base_subject("Reply time"), base_subject("ply time"));
    }
}
