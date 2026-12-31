Tighten this PR description:

"In this pull request, I have gone ahead and made a number of changes to the way that the cache works. Basically, the cache was previously not being invalidated in a correct manner whenever a branch was renamed, which could potentially lead to stale results being shown to users. To address this issue, I have now added invalidation on rename. It is worth noting that I also added a test. All tests pass."
