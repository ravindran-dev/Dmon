# Dmon Linux build entry point. See linux/docs/building.md.
SHELL := /bin/bash
B := linux/build
ISO ?= $(shell ls -t $(or $(DMON_OUT),linux/out)/iso/*-test.iso 2>/dev/null | head -1)
RELEASE_ISO ?=

.PHONY: deps lint test packages repository iso iso-full iso-net test-vm clean release keys

deps:
	sudo pacman -S --needed base-devel archiso devtools qemu-full edk2-ovmf mtools shellcheck python

lint:
	@for f in $(B)/*.sh linux/iso/profile/airootfs/usr/local/bin/* linux/session/dmon-session; do bash -n "$$f" || exit 1; done
	@if command -v shellcheck >/dev/null; then shellcheck -S warning $(B)/*.sh; else echo "shellcheck not installed (make deps)"; fi
	python3 -m compileall -q linux/installer linux/recovery linux/sdk linux/core
	@for j in linux/schemas/*.json branding/themes/*.json linux/tests/vm-plans/*.json; do python3 -m json.tool "$$j" >/dev/null || { echo "bad JSON: $$j"; exit 1; }; done
	@echo "lint ok"

test:
	@for c in rust/dmon-daemon rust/dmon-popups rust/dmon-cli rust/dmon-root; do \
	  cargo build --release --locked --manifest-path $$c/Cargo.toml && \
	  cargo test --release --locked --manifest-path $$c/Cargo.toml || exit 1; done
	python3 -m unittest discover -s tests
	python3 -m unittest discover -s linux/tests

keys:
	$(B)/keys.sh dev

packages:
	$(B)/build-packages.sh dmon
	$(B)/build-packages.sh swayfx

repository:
	$(B)/repo.sh build

iso: iso-full iso-net

iso-full:
	$(B)/build-iso.sh full

iso-net:
	$(B)/build-iso.sh net

test-vm:
	@test -n "$(ISO)" || { echo "no ISO: build one with DMON_TEST_HOOKS=1 make iso-net"; exit 1; }
	$(B)/test-vm.sh all "$(ISO)"

release: lint test
	$(B)/repo.sh promote "$(RELEASE_ISO)"

clean:
	rm -rf linux/out/build linux/out/packages linux/out/repo linux/out/iso linux/out/src linux/out/vm linux/out/test-results
