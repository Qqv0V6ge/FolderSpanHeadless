FROM docker.io/library/debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends nfs-ganesha nfs-ganesha-mem rpcbind && rm -rf /var/lib/apt/lists/*
