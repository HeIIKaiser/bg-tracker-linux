# Hearthstone deck tracker linux port

## Rules
- We want to implement step by step, never touch more than one feature at a time.
- Whenever you are done with a piece of implementation YOU MUST CHECK the rust-skills/SKILL.MD to review your code.
- After each improvement or feature YOU MUST let the user test the implementation. 
- You must always document your changes to the docs. 
- You must have an open-issues.md for tracking issues. 
- Implementation happens only in ./battlegrounds-tracker
- You always MUST create tasklists for yourself to not lose track of your current task. 
    - You can add tasks to the list for later but then add them to the open-issues.md
- You MUST maintain a tasks.md file in the project root to track current implementation progress.
    - Update tasks.md whenever you start, complete, or modify tasks.
    - Mark completed tasks with [x] and pending tasks with [ ].
    - Include the current phase and subtask being worked on.
- After each task complete (including running tests and reviewing using rust-skills) you MUST commit & push changes to git to https://github.com/steffektif/battlegrounds-tracker-linux 
    - For pushing you want to use gh-cli 
    - You only want to push changes inside ./battlegrounds-tracker/
- You must use openspec (./openspec/) framework to implement features
- You don't need to do a release build unless being told so. The user usually runs the last version by running `cargo run`
