# Agent instructions

`README.md` holds the full project conventions for humans. Read a README section only when the task needs it.

- Use the [`ponytail`](https://github.com/DietrichGebert/ponytail) skill for all coding work.
- Run `pnpm exec prek install` once after `pnpm install`. This installs the pre-commit checks.
- Run `pnpm exec prek run --all-files` regularly. Run it before pushing or creating a PR when those actions are authorized.
- Use ponytail skills to audit changes for every commit. Fix findings caused by the staged change before committing.
- Run the full `ponytail-audit` regularly. Run it before pushing or creating a PR when those actions are authorized.
- Use conventional commits. Keep commits focused and their messages concise.
- Do not add a `TODO` or `FIXME` comment without a linked GitHub issue.
- Change the version only when told to. Use `bump-my-version` as the README "Versioning" section describes.
- Follow the org PR and issue templates and conventions in [pvarki/.github](https://github.com/pvarki/.github).
- Write all documentation in Simplified Technical English (STE). Use short, active sentences and consistent terms. Give one instruction per sentence. Preserve exact commands and identifiers.
- If authorized to push, create a draft PR at first opportunity so CI can be utilized most effectively.
