//! Decides if the new text is better by numbers alone.
use super::trial::Run;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Runs on each side. With eight, solved tasks can win from 0 to 4 of 8 upwards.
pub(super) const RUNS: usize = 8;

/// The one number that a case names before its trial.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Number {
    Solved,
    /// New tokens, without cached reading.
    Tokens,
}

pub(super) struct Verdict {
    /// None means a clear gain.
    pub dropped: Option<&'static str>,
    /// How often chance alone gives a result at least this good.
    pub chance: Option<f64>,
    /// Every run gave its numbers, and the trial ran to its end or no further run could change the result.
    pub judged: bool,
    /// The old text led into the problem, so the change had a real trial.
    pub shown: bool,
}

/// Exact rank test for two sides of equal size, where a higher value is better.
fn chance(old: &[i64], new: &[i64]) -> f64 {
    let all: Vec<i64> = old.iter().chain(new).copied().collect();
    // Twice the mean rank, so ties stay whole numbers.
    let ranks: Vec<usize> = all
        .iter()
        .map(|v| {
            let below = all.iter().filter(|o| *o < v).count();
            let same = all.iter().filter(|o| *o == v).count();
            2 * below + same + 1
        })
        .collect();
    let seen: usize = ranks[old.len()..].iter().sum();
    let (mut total, mut good) = (0u32, 0u32);
    for pick in 0u32..1 << all.len() {
        if pick.count_ones() as usize != new.len() {
            continue;
        }
        total += 1;
        let sum: usize = (0..all.len())
            .filter(|i| pick & (1 << i) != 0)
            .map(|i| ranks[i])
            .sum();
        good += u32::from(sum >= seen);
    }
    f64::from(good) / f64::from(total)
}

/// Twice the median, so it stays a whole number.
fn middle(mut values: Vec<u64>) -> u64 {
    values.sort_unstable();
    let n = values.len();
    match n {
        0 => 0,
        _ => values[(n - 1) / 2] + values[n / 2],
    }
}

fn solved(runs: &[Run]) -> usize {
    runs.iter().filter(|r| r.solved).count()
}
fn errors(runs: &[Run]) -> usize {
    runs.iter().filter(|r| r.error).count()
}
fn fresh(runs: &[Run]) -> Option<Vec<u64>> {
    runs.iter().map(|r| r.fresh).collect()
}

/// Above this many solved tasks of the old text, no result of the new one is a clear gain.
pub(super) fn too_easy(number: Number, old: &[Run]) -> bool {
    number == Number::Solved && solved(old) > RUNS / 2
}

pub(super) fn judge(number: Number, old: &[Run], new: &[Run]) -> Verdict {
    let shown = !too_easy(number, old);
    let numbers = fresh(old).zip(fresh(new));
    let judged = numbers.is_some() && (!shown || old.len() >= RUNS && new.len() >= RUNS);
    let drop = |why, chance| Verdict {
        dropped: Some(why),
        chance,
        judged,
        shown,
    };
    if !shown {
        let why = "the old text solves the task too often, so the case does not show the problem";
        return drop(why, None);
    }
    if errors(new) > errors(old) {
        return drop("more runs failed with the new text", None);
    }
    if solved(new) < solved(old) {
        return drop("fewer tasks were solved with the new text", None);
    }
    let Some((before, after)) = numbers else {
        let why = "a run gave no token numbers or used another model, so the trial stopped there";
        return drop(why, None);
    };
    if !judged {
        return drop("the limit ended the trial before all runs", None);
    }
    let (chance, large) = match number {
        Number::Solved => {
            let values =
                |runs: &[Run]| runs.iter().map(|r| i64::from(r.solved)).collect::<Vec<_>>();
            (
                chance(&values(old), &values(new)),
                (solved(new) - solved(old)) * 5 >= RUNS,
            )
        }
        Number::Tokens => {
            let values = |v: &[u64]| {
                v.iter()
                    .map(|n| -i64::try_from(*n).unwrap_or(i64::MAX))
                    .collect::<Vec<_>>()
            };
            (
                chance(&values(&before), &values(&after)),
                middle(after) * 5 <= middle(before) * 4,
            )
        }
    };
    if large && chance < 0.05 {
        Verdict {
            dropped: None,
            chance: Some(chance),
            judged,
            shown,
        }
    } else {
        drop("no clear gain", Some(chance))
    }
}

pub(super) fn side(runs: &[Run]) -> Value {
    json!({
        "runs": runs.len(),
        "solved": solved(runs),
        "errors": errors(runs),
        "new_tokens": fresh(runs).map(|v| middle(v) / 2),
        "seconds": middle(runs.iter().map(|r| r.seconds).collect()) / 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(solved: usize, tokens: [u64; RUNS]) -> Vec<Run> {
        let run = |(i, fresh)| Run {
            solved: i < solved,
            error: false,
            fresh: Some(fresh),
            all: fresh,
            seconds: 1,
            model: None,
        };
        tokens.into_iter().enumerate().map(run).collect()
    }

    #[test]
    fn solved_tasks_win_only_from_the_documented_results() {
        let wins = |old, new| {
            let side = |n| runs(n, [100; RUNS]);
            judge(Number::Solved, &side(old), &side(new))
                .dropped
                .is_none()
        };
        let first: Vec<_> = (0..=RUNS)
            .map(|old| (0..=RUNS).find(|new| wins(old, *new)))
            .collect();
        let none = None;
        let needed = [Some(4), Some(6), Some(7), Some(8), Some(8)];
        assert_eq!(first, [&needed[..], &[none; 4]].concat());
        // The trial stops as soon as no result can win, and says why.
        for old in 0..=RUNS {
            let old = runs(old, [100; RUNS]);
            let verdict = judge(Number::Solved, &old, &old);
            assert_eq!(verdict.shown, solved(&old) < 5);
            assert_eq!(
                verdict.dropped.unwrap().contains("too often"),
                !verdict.shown
            );
            assert!(verdict.judged && judge(Number::Tokens, &old, &old).shown);
        }
        let early = &runs(8, [100; RUNS])[..5];
        assert!(judge(Number::Solved, early, early).judged);
    }

    #[test]
    fn tokens_need_both_a_large_and_a_steady_gain() {
        let old = runs(8, [100, 101, 102, 103, 104, 105, 106, 107]);
        let why = |new: [u64; RUNS]| judge(Number::Tokens, &old, &runs(8, new)).dropped;
        assert_eq!(why([80; RUNS]), None);
        // Steady but small, then large in the middle but as often worse as chance allows.
        assert_eq!(why([90; RUNS]), Some("no clear gain"));
        assert_eq!(
            why([50, 50, 50, 50, 60, 900, 900, 900]),
            Some("no clear gain")
        );
    }

    #[test]
    fn a_gain_never_hides_errors_lost_tasks_missing_numbers_or_missing_runs() {
        let old = runs(8, [100; RUNS]);
        let good = runs(8, [10; RUNS]);
        let why = |new: &[Run]| judge(Number::Tokens, &old, new).dropped;
        assert_eq!(why(&good), None);
        let short = judge(Number::Tokens, &old[..7], &good[..7]).dropped;
        assert!(short.unwrap().contains("limit"));
        let uneven = judge(Number::Tokens, &runs(7, [100; RUNS]), &good[..7]);
        assert!(!uneven.judged && uneven.dropped.unwrap().contains("limit"));
        assert!(why(&runs(7, [10; RUNS])).unwrap().contains("fewer"));
        let mut failed = good.clone();
        failed[0].error = true;
        assert!(why(&failed).unwrap().contains("failed"));
        let mut silent = good.clone();
        silent[0].fresh = None;
        let blind = judge(Number::Tokens, &old, &silent);
        assert!(!blind.judged && blind.dropped.unwrap().contains("no token numbers"));
    }
    #[test]
    fn a_side_shows_its_medians_and_equal_values_share_their_rank() {
        let shown = |runs: &[Run]| {
            let side = side(runs);
            (side["runs"].clone(), side["new_tokens"].clone())
        };
        let runs = runs(3, [80, 10, 30, 20, 50, 40, 70, 60]);
        assert_eq!(shown(&runs), (json!(8), json!(45)));
        assert_eq!(shown(&runs[..3]), (json!(3), json!(30)));
        assert_eq!(shown(&[]), (json!(0), json!(0)));
        // Four of the six ways to pick two values are at least as good as two shared middle ranks.
        assert!((chance(&[1, 3], &[2, 2]) - 4.0 / 6.0).abs() < 1e-9);
    }
}
