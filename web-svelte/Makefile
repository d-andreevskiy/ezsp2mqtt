NPM ?= npm

.PHONY: all install build dev check clean distclean

all: build

node_modules: package.json
	$(NPM) install --include=dev
	@touch $@

install: node_modules

build: node_modules
	$(NPM) run build

dev: node_modules
	$(NPM) run dev

check: node_modules
	$(NPM) run check

clean:
	rm -rf dist

distclean: clean
	rm -rf node_modules
	