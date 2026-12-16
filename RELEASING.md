# Releasing aq

## Version numbers

aq uses `0.MINOR.PATCH` ([SemVer](https://semver.org/#spec-item-4)). Before 1.0, a new MINOR is what breaks callers, the same reading Cargo uses for `0.x` versions ([Cargo Book: SemVer compatibility](https://doc.rust-lang.org/cargo/reference/semver.html)).

| Part | When it goes up | What it means |
| --- | --- | --- |
| MINOR (`0.7.0`, `0.8.0`) | A goal set in advance is done and verified | A milestone: where the project stands |
| PATCH (`0.7.1`, `0.7.2`) | Main is pushed with changes users get (`feat`, `fix`, `perf`) between two milestones | Delivery on the way to the next goal |
| `1.0.0` | aq has its first outside user | From then on breaking changes raise MAJOR, and the ledger gets migrations again |

## Milestones

- Every MINOR has one GitHub milestone titled with the version (`0.7.0`) whose description is its goal in one sentence.
- When a milestone closes, set the next goal right away, so every patch release says what it is heading toward.
- `just release minor` refuses without an open milestone that has a goal, puts the goal at the top of the release notes, and closes the milestone on `--yes`. Open issues in it are listed, not moved: decide where they go.

## Breaking changes

- A breaking change is anything a caller has to change for: a command, flag, output, exit code, the skill name or path, the `config.toml` format.
- Mark it in the commit body: `BREAKING CHANGE: <what callers change>` (`BREAKING-CHANGE:` and a `feat!:` subject count too), and update `skills/agent-quay/SKILL.md` in the same commit.
- The interface baseline `tests/acceptance/interface.txt` counts too: a line removed or changed since the last tag is treated as breaking unless the release says why not (`--not-breaking "<reason>"`, e.g. help wording only); the reason goes into the release notes.
- Breaking changes only ship in a MINOR. When one lands between milestones, close the current milestone early: release MINOR with what is done and move the rest of the goal to the next milestone.

## The ledger

Before 1.0 there are no migrations: `crates/aq-store/schema.sql` is the schema, and when it changes, the first run of the new aq clears the ledger and starts a fresh one (queued and running tasks, holds and past measurements are gone). Return holds before installing such a version.

## Steps

1. `just release` (or `just release minor`): preview only. It shows the version, the breaking changes it found and why, the milestone, and the release notes; it changes nothing.
2. `just release [minor] --local`: runs `just check`, bumps every version field, commits, tags and builds the universal binary, without pushing. Optional, to check the build. Afterwards undo it before `--yes`: `git tag -d v<version> && git reset --hard HEAD~1`.
3. `just release [minor] --yes`: all of the above, then pushes main and the tag, creates the GitHub release, closes the milestone and updates the Homebrew formula. Run it directly, not through `aq run`.

Giving a version (`just release 1.0.0`) is for crossing a major; a version on a new line must end in `.0`.

`--yes` checks `gh` login and a clean, up-to-date tap before changing anything. If it still stops partway, nothing is rolled back; finish by hand from the step it names: push main and the tag, `gh release create`, close the milestone (`gh api -X PATCH repos/xiatiandeairen/agent-quay/milestones/<n> -f state=closed`), update `Formula/aq.rb` in the tap. Rerunning the script does not work once the release commit exists.

The version rules are tested by `scripts/release-test.sh` (part of `just check`).
