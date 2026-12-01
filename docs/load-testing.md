# Load testing

`getman load` sends your requests from many virtual users at once and
reports how the service holds up: throughput, latency percentiles and
failures, second by second. It uses the same request files, environments,
checks and captures as everything else in Getman.

```sh
getman load                                     # the whole workspace, 10 users, 30 s
getman load checkout -e local --vus 50 -d 2m    # a folder
getman load checkout --vus 50 --ramp-up 10s \
  -t 'p95<300ms' -t 'error_rate<1%'             # pass or fail
getman load checkout --rate 200 --vus 100       # 200 iterations a second
getman load checkout --stage 30s:20 --stage 1m:200 --stage 30s:0 \
  -t 'p95<300ms'                                # users climb, then leave
getman load checkout --stack                    # with the stack running around it
```

In the UI, choose **Load test** from a folder or request's menu, or **Load
test the workspace** in the command palette. Ramp-up, rate, thresholds,
when to stop early and cookies are under **Options**, and **Copy command**
gives the same test for a terminal. Above the tabs are the verdict and the
main figures.

Before you start, the view says which servers the test sends to and what
will not work as a run does, such as a variable with no value. **Try one
pass** sends each request once, as one user, and shows how each went and,
for those that failed, what was sent and what the server said. Nothing is
kept. **Download JSON** saves the report of the test shown: the `report` part
of what `-r json` writes.

| Tab | |
| --- | --- |
| Overview | Charts of latency, requests, failures, the users busy (when a ramp-up changes them) and each service's CPU, and the most frequent errors. **Smoothed** draws each second as the average of it and the four before it; **Every second** draws what was measured. The figures table under the charts is never smoothed |
| Errors | Each sort of failure with how often it happened. Open one to see where it was sent, why it failed and the response body of the first one |
| Requests | The answers by class (2xx, 3xx, 4xx, 5xx, and requests that got none) with the status codes behind them, the data received, passes, connections opened and, with a rate, missed passes; then each request's counts and latency |
| Services | CPU and memory of the stack's services against their limits, when watched |
| Past tests | The reports kept, each with how it was set up and, if it failed, why. Name a test with the pencil, and mark one as the **baseline** with the bookmark: a later test of the same requests and environment then says how it differs from it, figure by figure. Tick two tests and choose **Compare** to see them side by side. A baseline is kept when older tests are deleted |

With several services, the chips above the service charts choose which to
show: click one to see it alone, click more to add them, and **All** to see
every one again.

Load test only servers you are allowed to. It can slow them down or take
them offline for others.

## How a test runs

Each **user** sends the requests in order, then starts again. One pass is
an **iteration**. A user keeps its own variables, captures and cookies, so
a login request followed by requests that use its token behaves like many
people using the service:

```yaml
# checkout/1-login.yaml
method: POST
url: "{{base}}/login"
checks:
  - status == 200
captures:
  token: json.token
```

Dynamic values such as `{{$uuid}}` are new in every request. Request files
are read once, before the test starts.

| | |
| --- | --- |
| Users | `--vus`, 1 to 2000. Default 10 |
| Length | `--duration`, up to an hour, default 30 s. `--iterations` stops after that many passes, all users together |
| Ramp-up | `--ramp-up` starts the users evenly over this time. With a rate, the rate rises over it instead |
| Rate | `--rate` starts this many iterations a second |
| Cookies | Each user has a jar of its own, empty at the start. `--no-cookies` turns cookies off. The workspace's saved cookies are neither used nor changed |

When the time is up, no new request starts, and those under way may
finish. <kbd>Ctrl</kbd> <kbd>C</kbd>, or **Stop** in the UI, ends the test
at once with a report of what was measured. A test started from the UI
goes on if the page is closed or reloaded: when the page is back, its tab
shows the test from the start and follows it to the end. If it ended while the
page was away, the tab says so and the report is under Past tests. Closing a
tab whose test is running asks first, and stops the test. Only one test runs
at a time: a tab whose test is running has a dot, and **Start** in the others
says where it is running. A test that another page started, or a tab that was
closed, can be followed from any tab with **Follow it here**, or stopped.
A test lasts as long as Getman does: when Getman stops, so does the test.

### Profiles

The settings of a test can be kept in a file of the workspace,
`load-profiles/checkout.yaml`, to commit and run again by anyone, in the UI
or from CI: `getman load --profile checkout`. In the Load test view,
**Profiles** lists them, **Save these settings as a profile** writes the
settings of the tab to a new file, and choosing one opens a tab for its
requests with its settings. The keys are in
[the workspace format](workspace-format.md#load-profiles).

### Stages

To see where a service gives way, change the users as the test goes.
`--stage 30s:20 --stage 1m:200 --stage 30s:0` goes to 20 users over 30
seconds, then to 200 over a minute, then lets everyone go over 30 seconds;
between two levels the number rises or falls evenly. The test lasts as long
as all the stages together, and its users are the most any stage reaches.
Stages replace `--vus`, `--duration`, `--iterations`, `--ramp-up` and
`--rate`.

In the UI, **Stages** under Options sets them in rows, with **Step up**,
**Spike** and **Ramp and hold** to start from, and a line showing how the
users will go. A user rests while there are fewer users than its number and
finishes the pass it is in before it does; a user that rests and is wanted
again keeps its variables and cookies.

With thresholds, the report says where the test **first went past one and
stayed there**: a threshold on a latency or the error rate missed for 3
seconds in a row, judged second by second, with the users busy when it
began. Where the load rises, that is where the service gave way. It is shown
above the thresholds, printed by the terminal, and kept in the report as
`breakpoint`.

### Stopping by itself

A server that is down shows nothing by being hit, so a test stops after 5
seconds in which every request failed, with that as its reason and exit
status 1. `--no-fail-fast` (**Stop if nothing succeeds** in the UI) turns
this off, for a test that sends requests meant to be refused. One request
that succeeds is enough to go on.

`--abort-on` ends a test that goes wrong without waiting for its time:
`--abort-on 'error_rate>20%'` stops it when more than a fifth of the
requests in a second fail, five seconds in a row (`--abort-for` changes
this; **Stop early above** in the UI). It reads each second of the test
with the thresholds' notation, so `p95>2s` works too. A second in which no
request finished neither counts nor starts the count again. A test stopped
this way did not pass.

### Without a rate, and with one

Without `--rate`, a user starts its next iteration as soon as the last one
ends. When the service slows down, fewer requests are sent, and the
latencies understate what people who keep arriving would see.

With `--rate`, iterations are due on a schedule, whatever the service
does. The latency of an iteration's first request counts from the moment it
was due, so waiting for a free user shows up. If there are never enough
users, the report says how many iterations were **missed**: add users, or
lower the rate. With one request in the test, the rate is requests a
second.

## What counts as failed

A request fails when:

- it cannot connect, times out or breaks off,
- a [check](checks.md) fails, or
- its status is 400 or more and none of its checks is about `status`.

So `status == 404` makes a 404 a success. This is stricter than
`getman run`, where a 500 without checks passes.

## Thresholds

A threshold is a condition on the whole test: `-t 'p95<300ms'`. Repeat the
flag for more. With thresholds, the test passes when all are met. Without
any, it passes when no request failed.

| Metric | |
| --- | --- |
| `p50`, `p90`, `p95`, `p99`, `max`, `mean` | Latency; `ms` (default) or `s` |
| `error_rate` | Failed requests, in percent |
| `rps` | Requests a second, on average |

The comparisons are `<`, `<=`, `>` and `>=`.

## Output

The terminal prints a line each second, then totals, each request's share,
what the stack's containers used, each sort of failure with how often it
happened and an example, and the thresholds.

Failures of one sort are counted together: the same request with the same
status and the same failed check or error. Up to 30 sorts are told apart.
An error response's body is read for its example, up to 2,000 characters;
a successful response's only where a check or capture reads it.

`-r json=load.json` writes the report, with a point for every second.
`--save` keeps it in `.getman/loads`, where the UI lists past tests; tests
run in the UI are always kept, the newest 20. Reports hold figures and one
message and address for each sort of failure, with the environment's
secrets masked, and no bodies or headers: response bodies are shown by the
terminal and the UI while you watch, and are never written to disk.

| Exit status | |
| --- | --- |
| 0 | Passed |
| 1 | A threshold was missed, a request failed with no thresholds set, or the test was stopped |
| 2 | The test could not run |

## With a stack

`--stack` starts the workspace's [stack](stack.md) if it is not running,
tests it, and stops it again. A stack that was already running is tested as
it is and left running. Add `--yes` where nobody can answer the approval
question.

While a stack is watched, each second also records every service's CPU and
memory in use, its limits, the share of time the CPU limit held it back,
and whether it was killed for running out of memory. In the UI, tick **Show
stack usage**; the charts share one cursor, so a rise in latency can be
read against the CPU at the same second. The figures come from Linux
control groups.

## Servers on other machines

Requests to this machine (`localhost`, `127.0.0.1`, `::1`) are sent. Any
other server, including one on your local network, must be allowed:
`--allow-host api.test` or `--allow-host api.test:8443` on the command
line, a confirmation in the UI. A request whose address only becomes known
during the test, from a capture, is checked when it is sent, and a redirect
to a server that is not allowed is not followed. A [proxy](http.md#proxies)
set on a request must be on this machine or allowed too, and requests to
this machine ignore a proxy from the environment.

## What is different from a run

- **Scripts do not run.** The test says which requests have some. Pass
  values between requests with captures.
- Only HTTP/1.1 and HTTP/2 requests. gRPC, WebSocket, event streams,
  Socket.IO and HTTP/3 are not supported.
- No data files and no delay between requests.
- A multipart body's files are read from disk each time it is sent.

Users who keep cookies each have connections of their own. With
`--no-cookies` they share them, and over HTTP/2 many users may travel on
very few connections; the report counts the connections opened.

## Reading the numbers

The load generator and a service on the same machine compete for its CPUs.
Limit the service with a [stack](stack.md), leave CPUs for Getman, and
treat the results as a way to **compare versions** of a service, not as the
capacity it will have in production.

As a point of reference, on an 8-core Linux laptop that was also running
the server, Getman sent about 35,000 requests a second to a trivial local
HTTP server with 50 users. Preparing 1,000 users took a few seconds before
the test began, and about 160 MB of memory. If your figures come near what
your machine can generate, the test is measuring the generator.
