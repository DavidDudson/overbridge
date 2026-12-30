# CI numbers from recorded runs. Times are in minutes.
# jq -n --slurpfile runs runs.json --slurpfile jobs jobs.jsonl -f ci-stats.jq
# runs.json: the run rows the skill writes. jobs.jsonl: one Actions job object per line, every attempt.

def secs: fromdateiso8601;
def mins: . / 60 * 10 | round / 10;
def pct($p): sort | if length == 0 then null else .[(length * $p | ceil) - 1] end;
def spread: {n: length, p50: pct(0.5), p90: pct(0.9)};
# A job cancelled before a runner took it has no steps, and its two times span the wait for one.
def ran: .conclusion != "skipped" and .started_at != null and .completed_at != null
  and (.conclusion != "cancelled" or (.steps // [] | length) > 0);
def took: [(.completed_at | secs) - (.started_at | secs), 0] | max;
def waited: [(.started_at | secs) - (.created_at | secs), 0] | max;
# GitHub rounds each job up to a whole minute; a self-hosted job is free.
def billed:
  if any(.labels // [] | .[] | ascii_downcase; . == "self-hosted") then 0
  else (took / 60) | ceil end;
def total(f): map(f) | add // 0;
def failed: .conclusion == "failure" or .conclusion == "timed_out";

# --arg gates <regex>: jobs that only report other jobs' results.
def gate: ($ARGS.named.gates) as $gates | $gates != null and (.name | test($gates));
# GitHub can queue a job a few seconds before the job it waits on is marked complete.
def queue_slack: 5;

# The chain that ends at the last job to finish: each step back is the job that finished
# last before this one was queued, which is what it was waiting on.
def chain:
  . as $all
  | def back($job):
      [$all[] | select(.id != $job.id and (.completed_at | secs) <= ($job.created_at | secs) + queue_slack
        and (.started_at | secs) < ($job.started_at | secs))]
      | if length == 0 then [$job] else back(max_by(.completed_at | secs)) + [$job] end;
  back(max_by(.completed_at | secs));

($runs[0] | map({key: (.databaseId | tostring), value: .}) | from_entries) as $run
| [$jobs | group_by([.run_id, .name, .started_at, .completed_at])[] | min_by(.run_attempt) | select(ran) | ($run[.run_id | tostring]) as $r | select($r != null)
    | . + {workflow: $r.workflowName, branch: $r.headBranch, sha: $r.headSha, queued_at: $r.createdAt}] as $rows
| ($rows | group_by([.run_id, .run_attempt])) as $attempts
# Runs whose first attempt had a job cancelled, counted before the never-started ones are dropped.
| [$jobs[] | select(.run_attempt == 1 and .conclusion == "cancelled") | .run_id] as $cut
| [$attempts[]
    | .[0].run_id as $id
    | select(.[0].run_attempt == 1 and all(.[]; .conclusion == "success") and all($cut[]; . != $id))
    | {workflow: .[0].workflow,
       wall: ((map(.completed_at | secs) | max) - (.[0].queued_at | secs)),
       chain: chain}
    | .path = (.chain | total(took))] as $green
| {
    sample: {
      runs: ($rows | map(.run_id) | unique | length),
      jobs: ($rows | length),
      from: ($rows | map(.queued_at) | min),
      to: ($rows | map(.queued_at) | max)
    },
    workflows: [$rows | group_by(.workflow)[] | .[0].workflow as $name
      | ($green | map(select(.workflow == $name))) as $g
      | {
          workflow: $name,
          red_rate: ([$runs[0][] | select(.workflowName == $name and (.databaseId as $id | any($rows[]; .run_id == $id)))
              | select(.conclusion == "success" or .conclusion == "failure" or .conclusion == "timed_out")]
            | if length == 0 then null else (map(select(failed)) | length) / length * 100 | round / 100 end),
          wall: ($g | map(.wall | mins) | spread),
          critical_path: ($g | map(.path | mins) | spread),
          minutes: (total(took) | mins),
          billed_minutes: total(billed),
          cancelled_minutes: (map(select(.conclusion == "cancelled")) | total(took) | mins),
          jobs: ([group_by(.name)[] | .[0].name as $job | {
              job: $job,
              run: (map(took | mins) | spread),
              queue: (map(waited | mins) | spread),
              minutes: (total(took) | mins),
              billed_minutes: total(billed),
              on_critical_path: ([$g[].chain[] | select(.name == $job)] | length)
            }] | sort_by(-.minutes))
        }] | sort_by(-.minutes),
    per_pr: ([$rows | group_by(.branch)[]
        | {minutes: (total(took) | mins), billed_minutes: total(billed), runs: (map(.run_id) | unique | length)}]
      | {minutes: (map(.minutes) | spread), billed_minutes: (map(.billed_minutes) | spread), runs: (map(.runs) | spread)}),
    failures: ([$attempts[] | (map(select(failed and (gate | not))) | length) as $together | .[] | select(failed and (gate | not))
        | . as $job
        | {
            workflow, job: .name, id, sha,
            step: ([.steps[]? | select(.conclusion == "failure" or .conclusion == "timed_out") | .name][0]),
            sole: ($together == 1),
            flaky: any($rows[]; .sha == $job.sha and .workflow == $job.workflow and .name == $job.name and .conclusion == "success"),
            lost: took
          }]
      | group_by([.workflow, .job, .step])
      | map({
          workflow: .[0].workflow, job: .[0].job, step: .[0].step,
          count: length,
          sole: (map(select(.sole)) | length),
          flaky: (map(select(.flaky)) | length),
          minutes: (total(.lost) | mins),
          examples: (map(.id) | .[-3:])
        })
      | sort_by(-.count, -.minutes))
  }
