#!/bin/sh
set -eu
cd "$(dirname "$0")"
body=$(cat)
case "$body" in
  *'"args":'*)
    first=$(head -n1 queue)
    tail -n +2 queue > next
    mv next queue
    printf '{"values":[%s],"durations":[1]}' "$first" ;;
  *) printf '{"id":"%064d","collected":1,"failed":0,"skipped":0}' 1 ;;
esac
