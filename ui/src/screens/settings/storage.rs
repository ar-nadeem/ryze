//! Limits for the library. A stricter one can clean up files soon after, so
//! this counts them first and asks.

use js_sys::Date;
use leptos::{prelude::*, task::spawn_local};

use super::{catalog::Item, parts::*, sections::Figure};
use crate::{
    api::{GetStats, LibraryFilter, ListLibrary, StorageSettings},
    ctx::Ctx,
    tauri::invoke,
    ui::{text::bytes, *},
};

const DAY_MS: f64 = 86_400_000.0;
/// The Rust side counts the limit like this too.
const GB: f64 = 1_073_741_824.0;

/// How many files a clean-up would move, and their size. `files` has time and
/// size of each. The same choice as in the Rust side: everything too old, then
/// the oldest until the rest fits.
fn affected(mut files: Vec<(f64, f64)>, limits: &StorageSettings, now: f64) -> (usize, f64) {
    files.sort_by(|a, b| a.0.total_cmp(&b.0));
    let limit = if limits.limit_gb == 0 { f64::INFINITY } else { f64::from(limits.limit_gb) * GB };
    let keep = if limits.keep_days == 0 { f64::INFINITY } else { f64::from(limits.keep_days) * DAY_MS };
    let mut total: f64 = files.iter().map(|f| f.1).sum();
    let (mut count, mut size) = (0, 0.0);
    for (ts, bytes) in files {
        if now - ts > keep || total > limit {
            total -= bytes;
            size += bytes;
            count += 1;
        }
    }
    (count, size)
}

fn stricter(next: u32, now: u32) -> bool {
    next != 0 && (now == 0 || next < now)
}

#[component]
pub fn Storage() -> impl IntoView {
    let ctx = Ctx::get();
    let stats = Fetch::repeat(|| GetStats {}, 10_000);
    let limits = setting(|s| s.storage.clone());

    // The limits being asked about. The lists show them until that is settled.
    let draft = RwSignal::new(None::<StorageSettings>);
    let shown = Memo::new(move |_| draft.get().unwrap_or_else(|| limits.get()));
    let checking = RwSignal::new(false);
    let asking = RwSignal::new(false);
    let question = RwSignal::new(String::new());
    let save = move |next: StorageSettings| ctx.save_settings(|s| s.storage = next);
    let pick = move |next: StorageSettings| {
        let now = limits.get_untracked();
        if !stricter(next.limit_gb, now.limit_gb) && !stricter(next.keep_days, now.keep_days) {
            save(next);
            return;
        }
        draft.set(Some(next.clone()));
        checking.set(true);
        spawn_local(async move {
            let files = invoke(ListLibrary { kind: LibraryFilter::All }).await;
            // The screen may be gone by now. Then nothing was agreed to.
            if checking.try_set(false).is_some() {
                return;
            }
            let after =
                format!("They go to the {}, so you can still get them back until you empty it.", crate::dom::trash());
            let text = match files {
                Ok(files) => {
                    let files = files.iter().map(|f| (f.ts, f.bytes)).collect();
                    match affected(files, &next, Date::now()) {
                        (0, _) => {
                            save(next);
                            draft.set(None);
                            return;
                        }
                        (1, size) => format!(
                            "About 1 file ({}) is over this limit and will be cleaned up within the hour. {after}",
                            bytes(size)
                        ),
                        (n, size) => format!(
                            "About {n} files ({}) are over this limit and will be cleaned up within the hour. {after}",
                            bytes(size)
                        ),
                    }
                }
                Err(_) => {
                    format!("Files over this limit will be cleaned up within the hour, the oldest first. {after}")
                }
            };
            question.set(text);
            asking.set(true);
        });
    };
    // Closing the question in any way settles it.
    Effect::new(move |was: Option<bool>| {
        let open = asking.get();
        if was == Some(true) && !open {
            draft.set(None);
        }
        open
    });
    let agree = move |()| {
        if let Some(next) = draft.get_untracked() {
            save(next);
        }
    };

    let sizes = Signal::derive(move || {
        numbers(&[0, 5, 10, 25, 50, 100, 250, 500, 1000], shown.read().limit_gb, |n| match n {
            0 => "No limit".into(),
            n if n >= 1000 && n % 1000 == 0 => format!("{} TB", n / 1000),
            n => format!("{n} GB"),
        })
    });
    let days = Signal::derive(move || {
        numbers(&[0, 7, 14, 30, 60, 90, 180, 365], shown.read().keep_days, |n| match n {
            0 => "Forever".into(),
            1 => "1 day".into(),
            365 => "1 year".into(),
            n => format!("{n} days"),
        })
    });

    let usage = move || match stats.reply.get() {
        None => view! { <Skeleton class="settings-wait" /> }.into_any(),
        Some(Err(error)) => view! { <p class="settings-none">{format!("Not available. {error}")}</p> }.into_any(),
        Some(Ok(now)) => {
            let used = now.library_bytes;
            let free = now.disk_free_gb.map_or("Not known".to_string(), |gb| format!("{gb:.0} GB"));
            let meter = move || {
                let limit = limits.read().limit_gb;
                (limit > 0).then(|| {
                    let share = (used / (f64::from(limit) * GB) * 100.0).clamp(0.0, 100.0);
                    let words = if used > f64::from(limit) * GB {
                        format!("Over your {limit} GB limit until the next clean-up, which runs about once an hour")
                    } else {
                        format!("{share:.0}% of your {limit} GB limit")
                    };
                    view! {
                        <div class="settings-meter" role="img" aria-label=format!("{share:.0}% of the limit used")>
                            <i style:width=format!("{share:.1}%")></i>
                        </div>
                        <p class="settings-hint">{words}</p>
                    }
                })
            };
            view! {
                <dl class="settings-figures">
                    <Figure name="Library" value=bytes(used) />
                    <Figure name="Free on this disk" value=free />
                </dl>
                {meter}
            }
            .into_any()
        }
    };

    view! {
        <Block item=Item::Usage>{usage}</Block>
        <Setting item=Item::LimitSize>
            <Select
                label="Size limit"
                options=sizes
                value=Signal::derive(move || shown.read().limit_gb.to_string())
                disabled=checking
                on_pick=move |n: String| pick(StorageSettings { limit_gb: n.parse().unwrap_or(0), ..limits.get_untracked() })
                attr:id="settings-limit"
            />
        </Setting>
        <Setting item=Item::KeepDays>
            <Select
                label="Keep files for"
                options=days
                value=Signal::derive(move || shown.read().keep_days.to_string())
                disabled=checking
                on_pick=move |n: String| pick(StorageSettings { keep_days: n.parse().unwrap_or(0), ..limits.get_untracked() })
                attr:id="settings-keep"
            />
        </Setting>
        <div class="settings-info">
            {icon("info")}
            <div>
                <b>"What clean-up touches"</b>
                <p>
                    "Only recordings, replays and screenshots that this app made, in its own recordings folder. Your other files are left alone, also in that folder. Clean-up moves files to the Recycle Bin, oldest first, and never deletes them for good. Empty the Recycle Bin to get the space back."
                </p>
            </div>
        </div>
        <Confirm
            open=asking
            title="Clean up older files?"
            text=question
            yes="Set limit"
            on_yes=agree
            attr:id="settings-storage-confirm"
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 100.0 * DAY_MS;

    fn files() -> Vec<(f64, f64)> {
        [(1.0, 2.0), (40.0, 3.0), (10.0, 4.0)].map(|(age, gb)| (NOW - age * DAY_MS, gb * GB)).to_vec()
    }

    fn moved(limit_gb: u32, keep_days: u32) -> (usize, f64) {
        let (count, size) = affected(files(), &StorageSettings { limit_gb, keep_days }, NOW);
        (count, size / GB)
    }

    #[test]
    fn counts_like_the_clean_up() {
        assert_eq!(moved(0, 0), (0, 0.0));
        assert_eq!(moved(9, 0), (0, 0.0));
        assert_eq!(moved(6, 0), (1, 3.0));
        assert_eq!(moved(5, 0), (2, 7.0));
        assert_eq!(moved(0, 30), (1, 3.0));
        assert_eq!(moved(0, 5), (2, 7.0));
        assert_eq!(moved(1, 1), (3, 9.0));
    }

    #[test]
    fn looser_limits_need_no_question() {
        assert!(stricter(5, 0) && stricter(5, 10));
        assert!(!stricter(0, 5) && !stricter(10, 5) && !stricter(5, 5));
    }
}
