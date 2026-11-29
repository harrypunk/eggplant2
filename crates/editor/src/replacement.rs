use helix_core::{Rope, Transaction};
use helix_view::{Document, View};

use crate::{EditorChange, ExactTextError, ExactTextReplacement};

/// Apply Helix transaction/history mechanics for an already authorized editor target.
pub(crate) fn apply(
    document: &mut Document,
    view: &mut View,
    replacement: ExactTextReplacement<'_>,
    active: bool,
    scrolloff: usize,
) -> Result<EditorChange, ExactTextError> {
    if replacement.old_text == replacement.new_text {
        return Err(ExactTextError::InvalidReplacement);
    }
    validate_target(document, &replacement)?;
    let range = exact_match(document.text(), replacement.old_text)
        .ok_or(ExactTextError::ExactTextConflict(replacement.buffer_id))?;
    let transaction = Transaction::change(
        document.text(),
        [(range.start, range.end, Some(replacement.new_text.into()))].into_iter(),
    );

    document.ensure_view_init(view.id);
    document
        .apply(&transaction, view.id)
        .then_some(())
        .ok_or(ExactTextError::ExactTextConflict(replacement.buffer_id))?;
    document.append_changes_to_history(view);
    if active {
        view.ensure_cursor_in_view(document, scrolloff);
    }

    Ok(EditorChange {
        buffer_id: replacement.buffer_id,
        path: replacement.path.to_path_buf(),
        revision: document.version(),
    })
}

fn validate_target(
    document: &Document,
    replacement: &ExactTextReplacement<'_>,
) -> Result<(), ExactTextError> {
    if document.path() != Some(replacement.path) {
        return Err(ExactTextError::PathMismatch(replacement.buffer_id));
    }
    let actual = document.version();
    if actual != replacement.expected_revision {
        return Err(ExactTextError::RevisionConflict {
            buffer_id: replacement.buffer_id,
            expected: replacement.expected_revision,
            actual,
        });
    }
    Ok(())
}

/// Resolve exactly one character range, with an empty anchor reserved for empty documents.
fn exact_match(text: &Rope, old_text: &str) -> Option<std::ops::Range<usize>> {
    if old_text.is_empty() {
        return (text.len_chars() == 0).then_some(0..0);
    }
    let source = text.to_string();
    let mut matches = source.match_indices(old_text).take(2);
    let (start_byte, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let end_byte = start_byte + old_text.len();
    Some(text.byte_to_char(start_byte)..text.byte_to_char(end_byte))
}
