#!/usr/bin/env bash

docker exec -it hermes-agent /usr/bin/ssh \
  -N -T \
  -i /opt/data/.ssh/hermes_agent \
  -p 22022 \
  -o BatchMode=yes \
  -o ExitOnForwardFailure=yes \
  -o StrictHostKeyChecking=accept-new \
  -o ServerAliveInterval=30 \
  -o ServerAliveCountMax=3 \
  -L 127.0.0.1:8765:127.0.0.1:8765 \
  hermes@172.18.0.1
