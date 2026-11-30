#!/bin/sh
# Stands in for podman in the stack's tests. It runs in the workspace,
# records each call in calls.log and answers `config` from config.json.
printf '%s\n' "$*" >>calls.log
case " $* " in
*" compose version "*) echo "Docker Compose version v2.0.0" ;;
*" config "*) cat config.json ;;
*" info "*) echo '{"host": {"cpus": 8, "memTotal": 17179869184}}' ;;
*" ps "*) ;;
*" up "*)
  echo "Container api Started" >&2
  if [ -f fail-up ]; then
    echo "port is already allocated" >&2
    exit 1
  fi
  ;;
esac
