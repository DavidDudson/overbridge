+++
title = "Webhooks"
weight = 7
+++

The [watch](@/docs/concepts/watch.md) polls GitHub every minute. Webhooks only make it react sooner: events are lost while the machine is off or the tunnel is down, and polling stays on.

The server listens on `127.0.0.1:47821/webhook` and nothing else, so GitHub cannot reach it until you set up delivery. The secret is in `<root>/.overbridge/webhook-secret` unless you set `watch.webhooks.secret-env` or `secret-command`. Send these events: `pull_request`, `pull_request_review`, `pull_request_review_comment`, `issue_comment`, `check_suite`, `check_run` and `push`.

## A tunnel

Point cloudflared, or smee.io with its client, at `http://127.0.0.1:47821/webhook`. Then add a repository or organisation webhook with the tunnel's URL, content type `application/json`, the secret and the events above. smee.io relays the raw body and headers, so the signature still verifies. Anyone who learns the channel URL can send a delivery, but only a valid signature gets through.

## For development

This needs the `gh-webhook` extension.

```sh
gh webhook forward --repo=OWNER/REPO \
  --events=pull_request,pull_request_review,pull_request_review_comment,issue_comment,check_suite,check_run,push \
  --url=http://127.0.0.1:47821/webhook --secret="$(cat <root>/.overbridge/webhook-secret)"
```

## Your own relay

Any forwarder that keeps the body and the `X-Hub-Signature-256`, `X-GitHub-Delivery` and `X-GitHub-Event` headers works.

Limits and checks: [webhooks](@/docs/reference/manual.md#webhooks).
