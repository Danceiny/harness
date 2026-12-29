#!/bin/bash
# Opened only by the setup button. Registration belongs to the person at their terminal.
set -eu
cd "$(dirname "$0")/../MacOS"
printf '%s\n' '允许 Harness 桌面端代表你提交今后的批准和拒绝，并验收、豁免和关闭任务？这不会批准当前请求，也不会改动任何任务。' \
  'Allow future decisions and task acceptance from Harness Desktop? No pending request will be approved and no task changed.' \
  '任何能在本机以你的身份运行的程序都可能使用此通道。' \
  'Local programs running as you may also use this channel.' \
  '输入 YES 并回车以启用，直接回车取消。Type YES to enable, or Return to cancel.'
read -r reply
if [[ "$reply" == YES ]]; then
  ./harness auth channel desktop
  echo '已开启。回到 Harness 并刷新。Return to Harness and refresh.'
fi
