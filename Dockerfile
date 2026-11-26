FROM scratch
COPY target/x86_64-unknown-linux-musl/release/openspeedtest-r-client  /
ENTRYPOINT ["/openspeedtest-r-client"]
