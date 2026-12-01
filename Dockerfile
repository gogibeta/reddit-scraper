# Stage 1: Build ultra-compact static-ish release binary
FROM rust:1.83-slim AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release

# Stage 2: Minimal distroless runtime (~20 MB total image)
FROM gcr.io/distroless/cc-debian12
COPY --from=builder /src/target/release/reddit-scraper /usr/local/bin/reddit-scraper
EXPOSE 8000
ENV PORT=8000
ENTRYPOINT ["/usr/local/bin/reddit-scraper"]
