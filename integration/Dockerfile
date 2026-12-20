# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT

FROM debian:13-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends openarena-server \
    && rm -rf /var/lib/apt/lists/*
EXPOSE 27960/udp
CMD ["/usr/games/openarena-server", "+set", "dedicated", "1", "+set", "rconPassword", "gcon-test", "+map", "oa_dm1"]
