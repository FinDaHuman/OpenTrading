//! Every text a write stores passes through here: NFC, trimmed, not blank, no secret, within its limit. One
//! place, so a new write path cannot forget a check. Messages name the field and never repeat what was typed:
//! it may be the secret.

use crate::error::{ErrorKind, StoreError};
use crate::limits::{Limit, count_chars};
use crate::secrets::looks_like_secret;
use unicode_normalization::UnicodeNormalization;

/// A required text field, stored without surrounding whitespace.
pub fn required_text(label: &str, value: &str, limit: Limit) -> Result<String, StoreError> {
    let text: String = value.nfc().collect();
    let text = text.trim();
    if text.is_empty() {
        return Err(StoreError::new(
            ErrorKind::Invalid,
            format!("«{label}» không được để trống."),
        ));
    }
    if looks_like_secret(text) {
        let message = format!(
            "«{label}» có chuỗi giống khoá bí mật (khoá API). Kho memory không lưu khoá; bỏ chuỗi đó rồi lưu lại."
        );
        return Err(StoreError::new(ErrorKind::Secret, message));
    }
    let (n, max) = (count_chars(text), limit.max());
    if n > max {
        let message = format!("«{label}» dài {n} ký tự, vượt giới hạn {max}.");
        return Err(StoreError::new(ErrorKind::Limit, message));
    }
    Ok(text.to_owned())
}

/// An optional text field: missing or blank is stored as absent.
pub fn optional_text(label: &str, value: Option<&str>, limit: Limit) -> Result<Option<String>, StoreError> {
    value
        .filter(|v| !v.trim().is_empty())
        .map(|v| required_text(label, v, limit))
        .transpose()
}

/// A list of short texts (conditions, tags): every item required, the count capped.
pub fn text_list(
    label: &str,
    values: &[String],
    count: Limit,
    each: Limit,
) -> Result<Vec<String>, StoreError> {
    check_count(label, values.len(), count)?;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| required_text(&format!("{label} {}", i + 1), v, each))
        .collect()
}

/// A list size against its limit.
pub fn check_count(label: &str, n: usize, limit: Limit) -> Result<(), StoreError> {
    let max = limit.max();
    if n > max {
        return Err(StoreError::new(
            ErrorKind::Limit,
            format!("«{label}» có {n} mục, vượt giới hạn {max}."),
        ));
    }
    Ok(())
}

/// The sum over a kind's active entries after this save, checked inside the write transaction.
pub fn check_total(label: &str, current: usize, adding: usize, limit: Limit) -> Result<(), StoreError> {
    let (sum, max) = (current + adding, limit.max());
    if sum > max {
        let message = format!(
            "Tổng {label} đang có hiệu lực sẽ là {sum} ký tự, vượt giới hạn {max} (hiện có {current})."
        );
        return Err(StoreError::new(ErrorKind::Limit, message));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn limit(v: &Value) -> Limit {
        use Limit::*;
        let all = [
            ConstraintItem,
            ConstraintTotal,
            StyleTotal,
            ThesisText,
            ThesisDetail,
            ThesisConditions,
            ThesisCondition,
            LessonTitle,
            LessonSummary,
            LessonExceptions,
            LessonDetail,
            LessonTags,
            LessonTag,
            LessonAppliesTo,
            DecisionAction,
            DecisionReason,
            DecisionExpectation,
            DecisionChangeMind,
            Alias,
        ];
        let name = v.as_str().unwrap();
        all.into_iter()
            .find(|l| format!("{l:?}").eq_ignore_ascii_case(name))
            .unwrap()
    }

    fn or_throws<T: Into<Value>>(r: Result<T, StoreError>) -> Value {
        r.map_or_else(|e| json!({ "throws": e.message }), Into::into)
    }

    #[test]
    fn as_before() {
        let module = "core/memory/store/text";
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let size = |v: &Value| v.as_u64().unwrap() as usize;
        check_plain(module, "requiredText", |a| {
            or_throws(required_text(&text(&a[0]), &text(&a[1]), limit(&a[2])))
        });
        check_plain(module, "optionalText", |a| {
            or_throws(optional_text(&text(&a[0]), a[1].as_str(), limit(&a[2])))
        });
        check_plain(module, "textList", |a| {
            let values: Vec<String> = a[1].as_array().unwrap().iter().map(text).collect();
            or_throws(text_list(&text(&a[0]), &values, limit(&a[2]), limit(&a[3])))
        });
        check_plain(module, "checkCount", |a| {
            or_throws(check_count(&text(&a[0]), size(&a[1]), limit(&a[2])))
        });
        check_plain(module, "checkTotal", |a| {
            or_throws(check_total(&text(&a[0]), size(&a[1]), size(&a[2]), limit(&a[3])))
        });
        check_plain("core/memory/store/secrets", "looksLikeSecret", |a| {
            looks_like_secret(&text(&a[0])).into()
        });
        check_plain("core/memory/limits", "countChars", |a| {
            count_chars(&text(&a[0])).into()
        });
    }
}
