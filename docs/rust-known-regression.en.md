# Real-model business rejection regression

[中文](rust-known-regression.md) | **English** | [Original evaluation (Chinese)](rust-four-area-evaluation.md)

The sealed v2 four-framework 7/8 results remain unchanged. Its rejected-expense
case expected `pending` without exposing the initial ticket state. The old
Taskloom run also guessed an unauthorized document ID. It made no business write.

Separate v3/v4 runners retain the original data, strict scoring and limits.
v3 exposes authorized IDs and initial ticket facts, scopes the read schema, and
enables native final JSON validation: fixture dev 4/4, real Qwen 7/8 (17 calls).
v4 also exposes the output shape and generic post-operation status semantics:
fixture dev 4/4, real `qwen3.8-max` 8/8 (17 calls). The permitted expense writes
once; the rejected expense remains pending with zero writes. Both real campaigns
used 34 subscription requests in total.

Each case retains the 8-model/8-tool/512-token/120-second limits; campaigns cap
requests at 64. No gold labels, fixture steps, citation answers or document text
are injected. Native JSON validation uses zero repairs because no verified
monetary spend cap was configured. Native uncertain spend remains uncertain.

The externally checked v4 profile SHA256 is
`db5eba8faebc98c26d6b85bd9a7d3a6758cea5c6723e1da980e260a3619df287`.
See [commands (Chinese)](rust-known-regression.md) and the
[source-bound receipt](acceptance/rust-known-regression-20261129.json).
Development failures and intermediate real failures remain in that receipt.

This is a known-case input-contract regression after observing failures, not an
unseen benchmark or independent human evaluation. Only Taskloom was rerun under
v4; it cannot be ranked against other frameworks' older-profile results.
