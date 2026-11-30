# Stacks

A stack is the containers of your repository's compose file, run by
[Podman](https://podman.io) with the CPU and memory you choose for this
machine. Use it to try a service at the size it has in production, or the
size your laptop can spare, and then [load test](load-testing.md) it.

The compose file is only read. Your limits are kept in Getman's own
folder and passed to compose as an extra file, so nothing in the
repository changes.

```sh
getman stack status                       # services, limits, what is running
getman stack limit api=cpus:1,mem:512m    # save limits
getman stack up                           # start, and wait until it is up
getman stack logs api                     # what a service logged
getman stack down                         # stop it; volumes are kept
```

In the browser and desktop UIs, open the stack with the box button in the
top bar, or **Open the stack** in the command palette.

## What you need

- Podman, with `podman compose` handing over to
  [Docker Compose](https://docs.docker.com/compose/) as its provider.
  `podman compose version` should name Docker Compose. `podman-compose`
  is not supported.
- Linux is what stacks are tested on. Podman's machines on macOS and
  Windows are not tested, and container usage is not shown there.
- The Flatpak build cannot reach Podman from its sandbox, and the phone
  apps have no Podman, so neither has stacks.

## Which files

Getman looks for `compose.yaml`, `compose.yml`, `docker-compose.yaml` or
`docker-compose.yml` in the workspace folder and then in each folder above
it, up to the root of the git repository, and takes the matching
`.override` file with it, as compose does.

To use other files, name them in `.getman/stack.yaml`, relative to the
workspace. They must be inside the repository.

## The settings file

```yaml
# .getman/stack.yaml
compose:                       # optional; found by name otherwise
  - ../deploy/compose.yaml
services:
  api: { cpus: 1, memory: 512m }
  db: { cpus: 2, memory: 1g }
ready: http://localhost:8080/health    # optional
```

The file is yours, on this machine: it is in `.getman/`, which git
ignores.

| Key | |
| --- | --- |
| `compose` | Compose files, in the order compose reads them |
| `services` | Limits by service name. `cpus` is a number such as `0.5`; `memory` needs a unit, such as `256m` or `2g`, and is at least `16m` |
| `ready` | An http or https address on this machine. After compose reports the services up, `stack up` waits up to 60 seconds for it to answer with success or a redirect |

A value you leave out stays as the compose file has it.

## How limits are applied

Before starting, Getman writes `.getman/stack.limits.yaml` and gives it to
compose after your files. For each limited service it sets both ways
compose can write a limit (`cpus` and `mem_limit`, and
`deploy.resources.limits`), because compose refuses a project where they
disagree. It also:

- sets `memswap_limit` to the memory limit, so a service that runs out of
  memory is killed rather than slowed down by swapping, and
- lowers a reservation of your file that is above the new limit.

Changed limits take effect at the next `stack up`, which recreates the
containers whose limits differ.

CPU limits cap how much CPU time a service gets. They do not tie it to
particular cores, so a load test on the same machine still shares them:
leave a few CPUs without a limit's claim on them.

## A project of its own

The stack runs as its own compose project, named after the workspace's
folder, such as `getman-shop-3f2a1b9c`. `stack down` stops only what
Getman started, not a copy of the services you run yourself. That has
consequences:

- Named volumes are the project's own, so a database starts empty.
- A volume with a fixed `name:` or marked `external` **is shared** with
  your other stacks, data and all.
- A service with a fixed `container_name`, or a published port that is
  taken, cannot start while your other copy runs.

`stack status` and the UI warn about each of these.

`stack down` keeps the volumes. `stack down --volumes`, or **Remove with
data** in the UI, deletes them.

## Approving a stack

A compose file can run anything on your machine: mount your home folder,
run privileged, or build and run whatever the repository holds. So Getman
asks before it starts a stack for the first time, and again when what the
compose files describe changes. `stack up` asks on a terminal; elsewhere,
such as in CI, pass `--yes`.

The answer is kept in your configuration folder, in
`getman/trusted-stacks.json`, not in the workspace, so a repository cannot
approve itself. It covers what compose reports for your files, including
the values they take from the environment and `.env`, and the `ready`
address. It does **not** cover the contents of Dockerfiles, build contexts
or mounted scripts: review those as you would any code you run.

Your own limits do not need a new approval.

Scripts and AI agents ([`getman mcp`](mcp.md)) cannot start or stop
stacks.

## Commands

| Command | |
| --- | --- |
| `stack status` | The services, their limits, what is running, warnings. Starts nothing |
| `stack limit SERVICE=LIMITS...` | Saves limits: `api=cpus:1,mem:512m`, or `api=none` to remove them. A value left out is kept. `--ready URL` sets the address to wait for; an empty one removes it |
| `stack up` | Starts the stack, or applies changed limits to a running one. `--limit SERVICE=LIMITS` limits this start only. `--yes` (`-y`) approves without asking |
| `stack down` | Stops and removes the containers. `--volumes` removes the volumes too |
| `stack logs [SERVICE]` | The end of the logs; `-n LINES`, default 100 |

All of them take `-w DIR` to name the workspace.

Closing Getman does not stop a stack. Run `stack down` when you are done.
