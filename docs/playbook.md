# Hackathon playbook

The recommended way to run a hackathon with this template: who does what, in which order,
and the habits that keep several people and their agents out of each other's way.
Commands and mechanics live in [`workflow.md`](workflow.md); this file is the game plan.

**Requirement:** every team member has Claude Code installed and logged in
([`setup.md`](setup.md)). Codex is optional; whoever has it can use `/codex:review` for the
final review.

## Roles

| Role | Who | Owns |
|---|---|---|
| **Lead** | one person, codes too | the repository, merging PRs, reassigning stale issues, guarding the scope in `IDEA.md` |
| **Builder** | everyone | claiming issues, building them in a worktree, opening PRs, reviewing others' PRs |
| **Owner of a shared file** | one named person per file | lockfile / `package.json`, migrations, API contract, generated code; everyone else asks the owner |

Write the owners into `IDEA.md` ("Shared contracts and owners").

## Before the event

- [ ] Everyone: [`setup.md`](setup.md) done (install, log in, check).
- [ ] Lead: one dry run — create a test repo from the template, start `claude`, `/project-init`, one issue end to end, then delete it.
- [ ] Lead: GitHub organization or account ready; teammates have accounts and can be invited.
- [ ] Decide the stack in advance if you can; it saves the most time in hour 0.

## Hour 0 — set up together (about 45 minutes, one screen)

1. **Lead** creates the repo from the template, creates the labels
   (`docs/agents/issue-tracker.md`), invites the team.
2. **Everyone** clones and starts `claude` once in the repo, accepting the trust and plugin
   prompts ([`setup.md`](setup.md) step 4).
3. **Together** fill `IDEA.md`: who has the problem, the demo journey in 3–6 steps, what is
   deliberately later, the riskiest assumption. Use superpowers `brainstorming` if stuck.
4. Run `/project-init` once (stack, commands, CI). Merge it.
5. **Agree on contracts**: API routes, data model, shared types. Put them in the repo as a
   file (types, OpenAPI stub) or an ADR in `docs/decisions/`.
6. **Name owners** for every shared file.
   If the project has a UI, the design owner creates the design system now with
   `ui-ux-pro-max` (`design-system/<project>/MASTER.md`, see
   [`workflow.md`](workflow.md#ui-work-and-the-design-system)); every UI issue builds on it.
7. **One person builds the skeleton** (folders, empty modules, types, a hello-world route) and
   merges it right away. Parallel work starts from this skeleton. If the demo runs deployed,
   the lead deploys the skeleton now ([`workflow.md`](workflow.md#deploy)).

## Hour 1 — plan and cut issues (about 30 minutes)

1. One person runs superpowers `writing-plans` for the whole demo.
2. `to-tickets` turns the plan into GitHub issues with blocking edges.
3. Review the issues together for five minutes:
   - Is each issue a **vertical slice** a user can see (UI → API → data), small enough for 1–3 hours?
   - Do two issues touch the same files? Re-cut or make one block the other.
   - Is the **demo path** covered first? Nice-to-haves get no label `ready-for-agent` yet.

## The build loop (repeat until the feature freeze)

```text
claim issue → own worktree → scout → TDD → tester → final review → PR → lead merges → merge main → next
```

| Step | Habit |
|---|---|
| Claim | Only issues without assignee and without open blockers. Assignee + `claimed` + comment `claimed: <branch>`. |
| Worktree | One writer per checkout: every agent session gets its own worktree, own `PORT`, own test DB. |
| Build | Tests first. Stay inside the files of your issue; anything else becomes a new issue. |
| Review | Fresh reviewer: Claude `reviewer` agent in a new session, or `/codex:review` if you have Codex. UI → also `web-design-guidelines` + browser check. Write the reviewed SHA into the PR. |
| PR | Small, with evidence (commands run, results). Label `needs-review`. |
| Merge | Lead merges with `--match-head-commit <reviewed-sha>` once CI is green. |
| After merge | `git fetch origin && git merge origin/main` in your other worktrees; remove the finished worktree. |

**Parallel agents:** at most 3 per person. Typical good split: one agent builds, one reviews
someone else's PR, one explores the next issue with `scout`. More agents burn usage limits
faster than they produce mergeable work.

## Team rhythm

- **Stand-up every 2–3 hours, 5 minutes:** what got merged, what is stuck, what is blocked.
  Lead reassigns issues without a handoff comment for more than 2 hours.
- **Handoff comment** on the issue whenever you stop, take a break or switch issues
  (status, next step, half-finished work, branch and SHA).
- **Main stays green.** If CI on `main` turns red, fixing it beats everything else; whoever
  merged last looks first (`gh-fix-ci`).
- **Decisions** others must know → 3–5 lines in `docs/decisions/`. Questions in chat are fine,
  but the answer goes into the issue.

## Time plan

Plan in phases of your **build time** (from the start of coding to the final pitch, minus
nights, talks and meals), not in clock hours. Write the feature freeze and the deadline into
`IDEA.md`.

| Phase | Share of build time | Focus |
|---|---|---|
| Setup | first ~5 % (at least 1.5 h) | Repo, `IDEA.md`, contracts, skeleton, issues, first deploy |
| Demo path | until ~25 % | Demo journey end to end, ugly but working — the most important milestone |
| Features | until ~65 % | Fill in features along the demo journey, one issue at a time |
| Polish | until ~80 % | What the demo shows: UI review, empty and error states, seed data |
| **Feature freeze** | **at ~80 %** | **No new features, only bug fixes and demo preparation** |
| Rehearse | until ~95 % | Demo twice on the build you will present, backup video |
| Buffer | last ~5 % | Do not merge anything risky now |

### Example: three days (start day 1 afternoon, pitch day 3)

| When | Focus |
|---|---|
| Day 1, first 2 h | Setup (hour 0 and hour 1 above), first deploy of the skeleton |
| Day 1, rest | Demo path end to end. **Goal for the evening: the journey works once, from a fresh start** |
| Day 2, morning | Features along the demo journey |
| Day 2, afternoon | Features, then polish what the demo shows |
| **Day 2, evening** | **Feature freeze.** Nice-to-haves only if the demo path is solid and someone is idle |
| Day 3, morning | Bug fixes, rehearse twice with a timer, record the backup video |
| Day 3, before the pitch | Buffer. Only the lead merges, only fixes |

### End of every day (multi-day events)

- `main` is green and deployed; the demo journey still works on it.
- Everyone writes a handoff comment on their open issue (status, next step, branch and SHA).
- Five-minute run-through of the demo journey; what broke becomes an issue for the morning.
- No merges after midnight: tired reviews let bugs through, and nobody is awake to fix `main`.
- Agree on the start time for the next morning and who opens the first stand-up.

## Rules of thumb

- **Demo path first.** A thin working journey beats three half-finished features.
- **Small PRs.** Ten small merges cause fewer conflicts than two big ones.
- **Lockfile conflict:** take `main`'s lockfile, reinstall, commit. Never merge it by hand.
- **Stuck for 30 minutes?** Say it at the next opportunity, not at the next stand-up.
- **Scope creep:** new ideas go into "Deliberately later" in `IDEA.md`, not into the current PR.
- **Secrets:** throwaway dev credentials only; nothing real in the repo directory.
- **External data:** download it on day 1 with the fetch script and demo from local files
  ([`workflow.md`](workflow.md#data)). Never let the demo depend on event Wi-Fi or a public API.
- **Codex reviews (optional) send code to OpenAI** — fine for hackathon code, not for someone else's secrets.

## Demo checklist

- [ ] The demo journey from `IDEA.md` works on the build you will present, from a fresh start.
- [ ] Seed or demo data is in place; no empty screens.
- [ ] Error and empty states do not look broken.
- [ ] Rehearsed twice with a timer; one person presents, one drives.
- [ ] Backup: screen recording of the full journey.
- [ ] README of the project says what it is and how to run it.
