//! Finds issues the user resolved and pull requests they got merged.
//!
//! Optional: needs a read-only token in an environment variable.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::growth::{Deed, FIRST_TRY_BONUS, ISSUE_EXP, PR_EXP};
use crate::{Result, http};

pub const TOKEN: &str = "TERMIMON_GITHUB_TOKEN";
const API: &str = "https://api.github.com";

pub struct GitHub {
    agent: ureq::Agent,
    token: String,
}

#[derive(Deserialize)]
struct Found {
    items: Vec<Item>,
}

/// An issue or pull request, in the form GitHub's search returns.
#[derive(Deserialize)]
struct Item {
    id: u64,
    closed_at: DateTime<Utc>,
    pull_request: Option<PullRequest>,
}

#[derive(Deserialize)]
struct PullRequest {
    url: String,
}

#[derive(Deserialize)]
struct Review {
    state: String,
}

impl GitHub {
    /// `None` when the user has not set a token.
    pub fn from_env() -> Option<Self> {
        let token = std::env::var(TOKEN).ok()?.trim().to_owned();
        (!token.is_empty()).then(|| GitHub {
            agent: http::agent(),
            token,
        })
    }

    /// Everything finished after `since` that is not `known` yet.
    pub fn deeds(&self, since: u64, known: impl Fn(&str) -> bool) -> Result<Vec<Deed>> {
        let since = DateTime::from_timestamp(since.try_into()?, 0)
            .ok_or("invalid time")?
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let issues = self.search(&format!(
            "is:issue is:closed reason:completed assignee:@me closed:>={since}"
        ))?;
        let prs = self.search(&format!("is:pr is:merged author:@me merged:>={since}"))?;
        let mut deeds = vec![];
        for item in issues.items.into_iter().chain(prs.items) {
            if known(&item.key()) {
                continue;
            }
            let first_try = match &item.pull_request {
                Some(pr) => self.passed_first_time(&pr.url)?,
                None => false,
            };
            deeds.push(item.deed(first_try));
        }
        Ok(deeds)
    }

    fn search(&self, query: &str) -> Result<Found> {
        let request = self
            .agent
            .get(format!("{API}/search/issues"))
            .query("q", query)
            .query("sort", "updated")
            .query("per_page", "100");
        Ok(self.fetch(request)?)
    }

    fn passed_first_time(&self, pr_url: &str) -> Result<bool> {
        let request = self.agent.get(format!("{pr_url}/reviews?per_page=100"));
        match self.fetch::<Vec<Review>>(request) {
            Ok(reviews) => Ok(nobody_asked_for_changes(&reviews)),
            // The token may not see reviews. Count the pull request anyway.
            Err(ureq::Error::StatusCode(403 | 404)) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn fetch<T: DeserializeOwned>(
        &self,
        request: ureq::RequestBuilder<ureq::typestate::WithoutBody>,
    ) -> std::result::Result<T, ureq::Error> {
        let bytes = request
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "termimon")
            .call()?
            .body_mut()
            .read_to_vec()?;
        serde_json::from_slice(&bytes).map_err(|e| ureq::Error::Io(e.into()))
    }
}

impl Item {
    fn key(&self) -> String {
        let kind = if self.pull_request.is_some() {
            "pr"
        } else {
            "issue"
        };
        format!("{kind}-{}", self.id)
    }

    fn deed(&self, first_try: bool) -> Deed {
        let exp = match self.pull_request {
            None => ISSUE_EXP,
            Some(_) if first_try => PR_EXP + FIRST_TRY_BONUS,
            Some(_) => PR_EXP,
        };
        Deed {
            key: self.key(),
            time: self.closed_at.timestamp().try_into().unwrap_or(0),
            exp,
        }
    }
}

fn nobody_asked_for_changes(reviews: &[Review]) -> bool {
    reviews.iter().all(|r| r.state != "CHANGES_REQUESTED")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewards_issues_and_pull_requests() {
        let found: Found = serde_json::from_str(
            r#"{"total_count":2,"items":[
                {"id":7,"closed_at":"2023-11-14T22:15:00Z","title":"bug"},
                {"id":8,"closed_at":"2023-11-14T22:15:01Z","pull_request":
                    {"url":"https://api.github.com/repos/a/b/pulls/1","merged_at":"x"}}]}"#,
        )
        .unwrap();
        let issue = found.items[0].deed(false);
        assert_eq!(
            (issue.key.as_str(), issue.time, issue.exp),
            ("issue-7", 1_700_000_100, 100)
        );
        assert_eq!(found.items[1].deed(false).exp, 50);
        assert_eq!(found.items[1].deed(true).exp, 100);
        assert_eq!(found.items[1].key(), "pr-8");
    }

    #[test]
    fn a_change_request_means_it_did_not_pass_first_time() {
        let reviews = |json| serde_json::from_str::<Vec<Review>>(json).unwrap();
        assert!(nobody_asked_for_changes(&reviews("[]")));
        assert!(nobody_asked_for_changes(&reviews(
            r#"[{"state":"COMMENTED"},{"state":"APPROVED"}]"#
        )));
        assert!(!nobody_asked_for_changes(&reviews(
            r#"[{"state":"CHANGES_REQUESTED"},{"state":"APPROVED"}]"#
        )));
    }
}
