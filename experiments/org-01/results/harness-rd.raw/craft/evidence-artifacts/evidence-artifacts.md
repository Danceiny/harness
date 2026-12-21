SUPERSEDED NOTE (not a pack; not listed in manifest.toml).

The evidence-artifact rules were folded into the `verify-before-merge` craft pack and the
`rd-experiments` custom domain pack. Nothing in this file is loaded as a pack body.

- Every experiment names the question, the command that ran, the inputs, the captured output, and the revision it ran on.
- The artifact lives in the repository under the experiments path so a second person can rerun it.
- Claims in the artifact must match captured output; mark anything not measured as a hypothesis.
- Results that cannot be reproduced are labeled as such and include the failing command and error.
- An experiment that would read personal data is not run until the data boundary is answered in writing.
