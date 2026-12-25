#!/bin/sh
# A real Kubernetes API server for the k8s lane bridge, on this machine, with no container runtime:
# etcd, kube-apiserver and kube-controller-manager as plain processes. There is no kubelet and no
# scheduler, so no pod ever runs: Deployments here have `replicas: 0`, whose rollout the controller
# manager completes without one. It is not a cluster, it is the API server a cluster's clients talk to.
#
#   rust/tests/fixtures/testbed/k8s-real.sh <dir>        download (once), start, seed; prints the kubeconfig
#   rust/tests/fixtures/testbed/k8s-real.sh <dir> stop   stop what it started
#
# It downloads from dl.k8s.io and github.com, so it is not part of `make verify`. Ports: etcd 23790 and
# 23800, the API server 16443. Then, with `<dir>/kubeconfig` as KUBECONFIG and the manifest it prints:
#   harness testbed conform lane
set -eu

K8S_VERSION=${K8S_VERSION:-v1.38.0}
ETCD_VERSION=${ETCD_VERSION:-v3.7.5}
ARCH=${ARCH:-amd64}

[ $# -ge 1 ] || { echo "usage: $0 <dir> [stop]" >&2; exit 2; }
mkdir -p "$1"
DIR=$(cd "$1" && pwd)
BIN=$DIR/bin
RUN=$DIR/run
mkdir -p "$BIN" "$RUN"

stop() {
    for name in kube-controller-manager kube-apiserver etcd; do
        if [ -f "$RUN/$name.pid" ]; then
            kill "$(cat "$RUN/$name.pid")" 2>/dev/null || true
            rm -f "$RUN/$name.pid"
        fi
    done
}

if [ "${2:-}" = stop ]; then
    stop
    echo "stopped"
    exit 0
fi

# Binaries, checked against the published checksums.
for name in kube-apiserver kube-controller-manager kubectl; do
    if [ ! -x "$BIN/$name" ]; then
        url=https://dl.k8s.io/release/$K8S_VERSION/bin/linux/$ARCH/$name
        curl -fsSL -o "$BIN/$name.part" "$url"
        echo "$(curl -fsSL "$url.sha256")  $BIN/$name.part" | sha256sum -c - >/dev/null
        chmod +x "$BIN/$name.part"
        mv "$BIN/$name.part" "$BIN/$name"
    fi
done
if [ ! -x "$BIN/etcd" ]; then
    tarball=etcd-$ETCD_VERSION-linux-$ARCH.tar.gz
    base=https://github.com/etcd-io/etcd/releases/download/$ETCD_VERSION
    mkdir -p "$DIR/download"
    curl -fsSL -o "$DIR/download/$tarball" "$base/$tarball"
    (cd "$DIR/download" && curl -fsSL "$base/SHA256SUMS" | grep " $tarball\$" | sha256sum -c - >/dev/null)
    tar -xzf "$DIR/download/$tarball" -C "$DIR/download"
    mv "$DIR/download/etcd-$ETCD_VERSION-linux-$ARCH/etcd" "$BIN/etcd"
fi

# A CA, the API server's certificate, the service-account key and one static token.
PKI=$DIR/pki
if [ ! -f "$PKI/apiserver.crt" ]; then
    mkdir -p "$PKI"
    openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=k8s-real-ca \
        -keyout "$PKI/ca.key" -out "$PKI/ca.crt" 2>/dev/null
    openssl req -newkey rsa:2048 -nodes -subj /CN=kube-apiserver \
        -keyout "$PKI/apiserver.key" -out "$PKI/apiserver.csr" 2>/dev/null
    printf 'subjectAltName=IP:127.0.0.1,DNS:localhost,IP:10.0.0.1\n' >"$PKI/san.ext"
    openssl x509 -req -in "$PKI/apiserver.csr" -CA "$PKI/ca.crt" -CAkey "$PKI/ca.key" -CAcreateserial \
        -days 30 -extfile "$PKI/san.ext" -out "$PKI/apiserver.crt" 2>/dev/null
    openssl genrsa -out "$PKI/sa.key" 2048 2>/dev/null
    openssl rsa -in "$PKI/sa.key" -pubout -out "$PKI/sa.pub" 2>/dev/null
    printf '%s,admin,admin,system:masters\n' "$(openssl rand -hex 16)" >"$PKI/tokens.csv"
fi
TOKEN=$(cut -d, -f1 "$PKI/tokens.csv")

KUBECONFIG=$DIR/kubeconfig
cat >"$KUBECONFIG" <<EOF
apiVersion: v1
kind: Config
clusters:
- name: k8s-real
  cluster:
    server: https://127.0.0.1:16443
    certificate-authority: $PKI/ca.crt
users:
- name: admin
  user:
    token: $TOKEN
contexts:
- name: k8s-real
  context: {cluster: k8s-real, user: admin}
current-context: k8s-real
EOF
export KUBECONFIG

stop
"$BIN/etcd" --name k8s-real --data-dir "$DIR/etcd" \
    --listen-client-urls http://127.0.0.1:23790 --advertise-client-urls http://127.0.0.1:23790 \
    --listen-peer-urls http://127.0.0.1:23800 --initial-advertise-peer-urls http://127.0.0.1:23800 \
    --initial-cluster k8s-real=http://127.0.0.1:23800 >"$RUN/etcd.log" 2>&1 &
echo $! >"$RUN/etcd.pid"
"$BIN/kube-apiserver" --etcd-servers http://127.0.0.1:23790 \
    --bind-address 127.0.0.1 --secure-port 16443 --advertise-address 127.0.0.1 --endpoint-reconciler-type none \
    --tls-cert-file "$PKI/apiserver.crt" --tls-private-key-file "$PKI/apiserver.key" --client-ca-file "$PKI/ca.crt" \
    --token-auth-file "$PKI/tokens.csv" --authorization-mode AlwaysAllow \
    --service-account-issuer https://kubernetes.default.svc --service-account-key-file "$PKI/sa.pub" \
    --service-account-signing-key-file "$PKI/sa.key" --service-cluster-ip-range 10.0.0.0/24 \
    >"$RUN/kube-apiserver.log" 2>&1 &
echo $! >"$RUN/kube-apiserver.pid"

tries=0
until "$BIN/kubectl" get --raw /readyz >/dev/null 2>&1; do
    tries=$((tries + 1))
    if [ "$tries" -gt 120 ] || ! kill -0 "$(cat "$RUN/kube-apiserver.pid")" 2>/dev/null; then
        echo "the API server did not become ready: see $RUN/kube-apiserver.log" >&2
        stop
        exit 1
    fi
    sleep 1
done

"$BIN/kube-controller-manager" --kubeconfig "$KUBECONFIG" --leader-elect=false \
    --controllers deployment,replicaset --service-account-private-key-file "$PKI/sa.key" \
    --secure-port 0 >"$RUN/kube-controller-manager.log" 2>&1 &
echo $! >"$RUN/kube-controller-manager.pid"

# The baseline `staging` runs search and web; lane t42 (task T-1) runs search at a commit written in
# the pod template's annotation; lane t43 runs search at a commit written in its image tag.
deployment() { # namespace name image [commit]
    annotations=""
    [ -n "${4:-}" ] && annotations=", annotations: {harness.dev/commit: \"$4\"}"
    cat <<EOF
---
apiVersion: apps/v1
kind: Deployment
metadata: {name: $2, namespace: $1, annotations: {harness.dev/repo: $2}}
spec:
  replicas: 0
  selector: {matchLabels: {app: $2}}
  template:
    metadata: {labels: {app: $2}$annotations}
    spec: {containers: [{name: $2, image: "$3"}]}
EOF
}
{
    cat <<EOF
apiVersion: v1
kind: Namespace
metadata: {name: staging}
---
apiVersion: v1
kind: Namespace
metadata: {name: lane-t42, labels: {harness.dev/lane: t42, harness.dev/task: T-1}}
---
apiVersion: v1
kind: Namespace
metadata: {name: lane-t43, labels: {harness.dev/lane: t43}}
EOF
    deployment staging search registry.invalid/search:base111
    deployment staging web registry.invalid/web:base222
    deployment lane-t42 search registry.invalid/search:abc1234 abc1234
    deployment lane-t43 search registry.invalid/search:def5678
} | "$BIN/kubectl" apply -f - >/dev/null
"$BIN/kubectl" -n lane-t42 rollout status deployment/search --timeout 60s >/dev/null
"$BIN/kubectl" -n lane-t43 rollout status deployment/search --timeout 60s >/dev/null

cat >"$DIR/lane.toml" <<EOF
# .harness/providers/lane.toml, with KUBECONFIG=$KUBECONFIG
name = "lane"
command = "harness testbed serve k8s-lane --baseline staging --kubectl $BIN/kubectl --context k8s-real"
dimensions = ["code", "route"]
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "platform team"
[scenario]
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
EOF
echo "kubeconfig: $KUBECONFIG"
echo "manifest: $DIR/lane.toml"
