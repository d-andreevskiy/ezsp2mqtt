APP_NAME ?= rk3328-zigbee
BTN_NAME ?= rk3328-button
WWW_NAME ?= rk3328-web
TARGET   ?= aarch64-unknown-linux-gnu
TOOLCHAIN_DIR ?= /home/dima/novicare/rk3328/buildroot/output/rockchip_rk3328/host/bin
LINKER   ?= $(TOOLCHAIN_DIR)/aarch64-buildroot-linux-gnu-gcc

GATEWAY_IP   ?= 192.168.1.239
GATEWAY_USER ?= root
GATEWAY_DIR  ?= /root

export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER = $(LINKER)
export RUSTFLAGS = -C link-self-contained=no

RELEASE_DIR := target/$(TARGET)/release
BIN_PATH    := $(RELEASE_DIR)/$(APP_NAME)
BTN_PATH    := $(RELEASE_DIR)/$(BTN_NAME)
WWW_PATH    := $(RELEASE_DIR)/$(WWW_NAME)

.PHONY: all build check clean distclean deploy run web-build

all: build

web-build:
	$(MAKE) -C web-svelte build

build: web-build
	cargo build --release --target $(TARGET) --bins

check:
	cargo check --target $(TARGET) --bins

deploy: build
	scp $(BIN_PATH) $(BTN_PATH) $(WWW_PATH) $(GATEWAY_USER)@$(GATEWAY_IP):$(GATEWAY_DIR)/

run: deploy
	ssh $(GATEWAY_USER)@$(GATEWAY_IP) "chmod +x $(GATEWAY_DIR)/$(APP_NAME) $(GATEWAY_DIR)/$(BTN_NAME) $(GATEWAY_DIR)/$(WWW_NAME) && $(GATEWAY_DIR)/$(APP_NAME)"

clean:
	cargo clean
	$(MAKE) -C web-svelte clean

distclean: clean
	$(MAKE) -C web-svelte distclean
