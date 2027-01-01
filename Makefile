# ABOUTME: Local convenience targets for libvirt-top.
# ABOUTME: CI runs the underlying commands directly, never make.

CARGO ?= cargo
MANIFEST := rust/Cargo.toml

.DEFAULT_GOAL := help

.PHONY: help screenshot install typecheck fmt fmt-fix lint test e2e e2e-host e2e-agent run package package-test scripts-test scan check

help: ## Show the targets
	@awk 'BEGIN {FS = ":.*## "} /^[a-zA-Z0-9_ -]+:.*## / {printf "  %-22s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

install: ## Download the locked crates
	$(CARGO) fetch --locked --manifest-path $(MANIFEST)

fmt-fix: ## Format the files
	$(CARGO) fmt --all --manifest-path $(MANIFEST)

fmt: ## Check the format
	$(CARGO) fmt --all --manifest-path $(MANIFEST) -- --check

lint: ## Run clippy
	$(CARGO) clippy --manifest-path $(MANIFEST) --all-targets -- -D warnings

typecheck: ## Check the types
	$(CARGO) check --locked --all-targets --manifest-path $(MANIFEST)

test: ## Run the Rust tests
	$(CARGO) test --manifest-path $(MANIFEST)

e2e: ## Run the CLI end-to-end tests
	$(CARGO) test --manifest-path $(MANIFEST) --test cli

e2e-host: ## Test against a real host (LIBVIRT_TOP_E2E_URI)
	@test -n "$$LIBVIRT_TOP_E2E_URI" || { echo "set LIBVIRT_TOP_E2E_URI to a libvirt URI first"; exit 1; }
	$(CARGO) test --manifest-path $(MANIFEST) --test e2e_host -- --ignored --nocapture

e2e-agent: ## Test the guest agent (LIBVIRT_TOP_E2E_URI, _DOMAIN, _FILE)
	@test -n "$$LIBVIRT_TOP_E2E_URI" || { echo "set LIBVIRT_TOP_E2E_URI to a libvirt URI first"; exit 1; }
	@test -n "$$LIBVIRT_TOP_E2E_DOMAIN" || { echo "set LIBVIRT_TOP_E2E_DOMAIN to a domain first"; exit 1; }
	@test -n "$$LIBVIRT_TOP_E2E_FILE" || { echo "set LIBVIRT_TOP_E2E_FILE to a file in the guest first"; exit 1; }
	$(CARGO) test --manifest-path $(MANIFEST) --test guest_file -- --ignored --nocapture

run: ## Start the UI (ARGS=...)
	$(CARGO) run --manifest-path $(MANIFEST) -- $(ARGS)

# rsvg-convert draws the text, so this needs the JetBrainsMono Nerd Font and ImageMagick.
screenshot: ## Make the picture of the README
	$(CARGO) run --manifest-path $(MANIFEST) --example screenshot > rust/target/screenshot.svg
	rsvg-convert rust/target/screenshot.svg --output rust/target/screenshot.png
	magick rust/target/screenshot.png -define webp:lossless=true docs/images/screenshot.webp

package: ## Build the package
	scripts/package.sh

package-test: ## Test the package install
	bats tests/packaging/install.bats

scripts-test: ## Run the tests of the scripts
	bats tests/scripts tests/sbom

scan: ## Scan the files for secrets
	betterleaks fs --config .betterleaks.toml --no-banner --redact .

check: fmt lint typecheck test scripts-test scan ## Run all the checks
