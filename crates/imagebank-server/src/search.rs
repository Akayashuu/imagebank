use std::fmt::Display;
use std::str::FromStr;

use imagebank_core::{Cursor, InvalidInput, SearchQuery};

use crate::error::ApiError;

const UNKNOWN_PARAMETER: &str = "this is not a search parameter, use one of: project, collection, status, tag, min_rating, generator, seed, text, limit, offset, after";

pub(crate) fn search_query(pairs: Vec<(String, String)>) -> Result<SearchQuery, ApiError> {
    let mut query = SearchQuery::default();
    for (key, value) in pairs {
        match key.as_str() {
            "project" => query.project = Some(parsed(&key, &value)?),
            "collection" => query.collection = Some(parsed(&key, &value)?),
            "status" => query.statuses.push(parsed(&key, &value)?),
            "tag" => query.tags.push(parsed(&key, &value)?),
            "min_rating" => query.min_rating = Some(parsed(&key, &value)?),
            "generator" => query.generator = Some(parsed(&key, &value)?),
            "seed" => query.seed = Some(parsed(&key, &value)?),
            "text" => query.text = Some(value),
            "limit" => query.limit = parsed(&key, &value)?,
            "offset" => query.offset = parsed(&key, &value)?,
            "after" => query.after = Some(cursor(&value)?),
            _unknown => return Err(ApiError::invalid(UNKNOWN_PARAMETER)),
        }
    }
    Ok(query)
}

fn cursor(value: &str) -> Result<Cursor, ApiError> {
    value
        .parse()
        .map_err(|error: InvalidInput| ApiError::invalid(error.to_string()))
}

fn parsed<T>(key: &str, value: &str) -> Result<T, ApiError>
where
    T: FromStr,
    T::Err: Display,
{
    value
        .parse()
        .map_err(|error| ApiError::invalid(format!("`{key}`: {error}")))
}

#[cfg(test)]
mod tests {
    use imagebank_core::Status;

    use super::*;

    fn pairs(raw: &[(&str, &str)]) -> Vec<(String, String)> {
        raw.iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn repeated_statuses_and_tags_accumulate() {
        let query = search_query(pairs(&[
            ("status", "keep"),
            ("status", "maybe"),
            ("tag", "hero"),
            ("limit", "5"),
        ]))
        .unwrap();
        assert_eq!(query.statuses, [Status::Keep, Status::Maybe]);
        assert_eq!(query.tags.len(), 1);
        assert_eq!(query.limit, 5);
    }

    #[test]
    fn an_unknown_parameter_or_bad_value_is_named() {
        let unknown = search_query(pairs(&[("colour", "red")])).unwrap_err();
        assert_eq!(
            unknown.to_string(),
            "this is not a search parameter, use one of: project, collection, status, tag, min_rating, generator, seed, text, limit, offset, after"
        );
        let bad = search_query(pairs(&[("seed", "eleven")])).unwrap_err();
        assert!(bad.to_string().starts_with("`seed`: "));
    }

    #[test]
    fn an_unknown_parameter_is_not_echoed() {
        let key = "qzx".repeat(3_413);
        let unknown = search_query(pairs(&[(key.as_str(), "1")])).unwrap_err();
        let message = unknown.to_string();
        assert!(message.len() < 300, "{} bytes", message.len());
        assert!(!message.contains(&key));
        assert!(message.contains("project, collection, status"), "{message}");
    }

    #[test]
    fn a_cursor_is_read_back_and_a_malformed_one_is_named() {
        let query = search_query(pairs(&[("after", "1700000000000.5")])).unwrap();
        assert_eq!(query.after.unwrap().to_string(), "1700000000000.5");
        let malformed = search_query(pairs(&[("after", "nonsense")])).unwrap_err();
        assert_eq!(
            malformed.to_string(),
            "`after` is not a search cursor, pass the `next` of a previous page"
        );
    }
}
