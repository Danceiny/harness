#!/bin/sh
# forbid.sh <regular expression> <file or directory>: fails and names each line that matches.
# For a project without an architecture tool. It reads text, not imports: a tool that knows the language is better.
set -u
if [ -z "$(find "$2" -type f 2>/dev/null | head -n 1)" ]; then
    echo "forbid.sh: there is nothing to read in $2"
    exit 2
fi
grep -rnE -e "$1" -- "$2" /dev/null
case $? in
    0) exit 1 ;;
    1) exit 0 ;;
    *) exit 2 ;;
esac
