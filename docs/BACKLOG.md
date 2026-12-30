# Pilot backlog

Started on 2026-12-30. Checked items are built. Order inside a section is the suggested order.

This repository is public: names and details of client projects stay out of this file.

**The idea behind it:** the pilot runs one-shot jobs, but the owner's work is long tasks with many decisions. The task
becomes the centre; `/ask` and `/pr` become two of the things that can happen inside one.

## 1. Small fixes

- [x] **Fresh code for `/ask`.** Jobs started from the `HEAD` of the owner's checkout, which can be hundreds of commits
      old. Now they fetch and use the newest remote code that has everything in the checkout.
- [x] **Base branch per repo.** `pr.bases`.
- [x] **Screenshots from groups**, when the owner asks about the group or it is trusted.
- [x] **Another agent when one is out of credits.** `fallback` on an agent.
- [x] **Morning summary hid open requests** when none of them had a date.
- [ ] **Read-only data for investigations.** Needs a database user that can only read, made by the owner, in a `.env` that
      the project links, and an agent with `permissions = "auto"`. The pilot already supports the rest.

## 2. Notes: write, ask, save

- [ ] **Just write.** A plain note is saved as it is, with no answer, only a ✅ reaction. Text, voice (transcript),
      pictures, links and files.
- [ ] **Ask and save.** The answer is kept with its question. Also "save this" as a reply to any message or answer.
- [ ] **Find it again.** "What did I note about X?" searches notes and saved answers; a page for them in the web UI.
- [ ] **Turn a note into something.** Reply "make it a task" or "remind me on Friday".

Plain code decides that a message is a note: by the group it is in (section 4), or by a first word such as `note` /
`anota`. A model never decides to throw one away. A note is saved before anything else happens to it.

*Done when:* ten notes in a day get no unwanted answer, and each one can be found a week later.

## 3. Tasks

- [ ] **Task record.** Source, project, agent conversation, worktrees, PRs, decisions, steps in production, and what it
      waits for. Requests from chats become tasks when work starts; the owner can also create one from nothing.
- [ ] **States that follow the work:** investigating, needs you, working, in review, deploying, watching, done. A sent or
      discarded draft alone does not decide it.
- [ ] **One conversation per task.** The owner's exact words go to the task's agent. The small model only picks the task,
      and asks when it is not sure.
- [ ] **Keep the worktree** until the task is done, so follow-up changes continue in the same branch.
- [ ] **GitLab.** Merge requests through `glab`, next to GitHub.
- [ ] **CI results** come back to the task; a failure can be fixed in the same branch.
- [ ] **Continue on the computer.** "Open #12" gives the command that resumes the same Claude Code or Codex session.
- [ ] **Daily by state:** needs you, running, waiting for others, stalled.

### More tools than `/ask` and `/pr`

| Tool | What it does | Needs an ok |
|---|---|---|
| `note`, `save`, `find` | Section 2 | No |
| `task` | Create, list, close, or move to its own group | No |
| `investigate` | Chat, screenshots, code and read-only data together; ends in a diagnosis and a draft | No |
| `change` | Edit, test and push, again and again in the same branch | Before the first push |
| `merge` | Merges the exact commit the owner saw, only with green CI | Every time |
| `act` | A step in production: rehearsal first, then the change, then a check | Every time |
| `watch` | Waits for something (a deploy, a first real case, a date), checks it and reports | No, it only reads |

An ok is always read by plain code and covers only the step that was shown.

*Done when:* a real task goes from a group message to a merged change and a checked deploy without copying anything by hand.

## 4. A place for big tasks: community and groups

One WhatsApp community with only the owner's own numbers in it.

| Group | Use |
|---|---|
| Notes | Everything written here is saved, no answers |
| Daily | Morning summary and what needs the owner |
| One per **big** task | The whole conversation with that task's agent |

Small tasks stay in the owner's chat, as replies to the task's message. "Make #12 big" creates its group and posts the
summary so far. When the task is done the group is archived, not deleted.

**Already there:** the daemon creates groups (`/api/group-create`), and the pinned library creates communities and groups
inside them. The number that runs the pilot is not the one the owner writes from, so its messages arrive like anyone
else's.

**To build:**

- [ ] Try it by hand first: one group with both numbers, for one real task.
- [ ] Let the pilot answer in linked groups; today it converses only in the owner's own chat (`commands.rs`,
      `to_assistant` and `converse`).
- [ ] Link a group to a task or to notes. Only messages from the owner's numbers count, and if anyone else joins, the
      pilot stops there and says so.
- [ ] **One pilot per group.** Every number in the group has its own daemon and pilot, and both would see each message
      and command. The others must ignore linked groups.
- [ ] Community endpoints in the daemon (create, add a group). Plain bridge features, no pilot logic.
- [ ] Create groups only when the owner asks, at a slow pace, so WhatsApp does not see it as spam.

*Done when:* two big tasks run at once in two groups and neither gets the other's messages.

## 5. Task page in the web UI

WhatsApp is good for deciding and bad for reading a diff. Each task gets a page with its conversation, decisions, PRs with
CI, production steps and what it waits for. The group and the page show the same task; an answer in either one counts.

## 6. Factory

The design in `plans/2026-12-29-factory-design.md` stays for checking piles of pull requests. Its orders should be these
tasks, so it comes after section 3.

## Open questions

- Where should notes live: only in `pilot.db`, or also as Markdown files the owner can open elsewhere?
- Should a project have a permanent group, or only its big tasks?
