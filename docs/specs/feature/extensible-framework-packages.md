# Extensible framework packages

## Intent

BonesDeploy framework support is currently divided between compiled Rust registries, embedded scaffold assets, and framework-specific provisioning branches. Adding or changing a framework therefore requires rebuilding BonesDeploy even when the difference is only data.

Frameworks shall instead be project-local packages described by a validated `infra/framework/framework.ron`. Built-in and user-authored frameworks shall use the same definition and runtime interpreter. A project owner can select a framework package from a local directory, commit the resulting project configuration and package assets, inspect them, and provision them without adding a framework-specific Rust branch.

## Definitions

- **Framework package:** A source directory containing `infra/framework/framework.ron`, optional framework templates and environment examples under `infra/framework/`, and build or prepare scripts under `infra/deployment/`.
- **Built-in framework:** A framework package shipped with BonesDeploy and selected by its identifier.
- **Custom framework:** A framework package selected from a local directory rather than the embedded catalog.
- **Installed framework:** The package assets installed into the project together with the selected definition embedded in `infra/config.ron`; the source `framework.ron` is not installed as a project file.
- **Framework interpreter:** The shared Rust behavior that validates a framework definition and converts its declared installer, web, service, permission, shared-directory, and validation facts into existing BonesDeploy and BonesInfra behavior.

## Scope

This feature includes RON definitions for every existing built-in framework; local-directory framework selection during `bonesdeploy init`; embedding the selected definition in `infra/config.ron` with package assets under `infra/framework/` and `infra/deployment/`; the static, reverse-proxy, and PHP-FPM web shapes already used by built-ins; existing Node, distribution Python, distribution Ruby, PHP, and apt installation capabilities; project services; permissions; shared directories; release validation; environment examples; build and prepare assets; manifest derivation; and one framework-independent placeholder page.

Definitions use `Framework(...)` at the top level and the field names `permissions` and `shared`. Framework-specific templates live under `infra/framework/templates/`. Framework build and prepare scripts remain under `infra/deployment/`; initialization does not install the source `framework.ron`.

Service declarations may request only the Rust-defined AppArmor capabilities
`Python`, `SharedLibraries`, `SharedEnvironment`, and `NodeNativeAddons`.
`NodeNativeAddons` permits executable mapping of shipped `.node` files beneath
the release tree. Static variants cannot declare runtime installers or services;
unsupported combinations are rejected instead of silently omitted.

The package format does not provide arbitrary privileged shell hooks, remote package registries, Git downloads, dynamic Rust plugins, or a general expression language. Privileged system paths, operation ordering, service ownership, deletion safety, and installer implementations remain controlled by Rust. Existing Docker Compose behavior remains supported but is not made framework-programmable by this feature.

## Rules

### Local packages install as project frameworks

`bonesdeploy init --template <directory>` accepts a valid local framework package, applies its questions and defaults, and installs its files into the established project locations. Package paths must remain relative to the package and may not escape it.

Examples:

- A package containing `infra/framework/framework.ron`, templates, and `infra/deployment/build/` produces a project with its definition embedded in `infra/config.ron` and its templates and scripts in the corresponding project locations.
- A package path containing `../` or an absolute destination is rejected before any package file is installed.

### Installed definitions drive native provisioning

Native site provisioning reads the framework definition embedded in `infra/config.ron` and interprets its declared web runtime, installers, services, permissions, shared directories, and validation without matching the framework identifier in Rust.

Examples:

- A custom identifier with a static web declaration prepares the same native static resources as a built-in static framework.
- A custom identifier with a reverse-proxy service prepares a project service, listener, ingress, and security resources from its declaration.

### Built-ins preserve framework behavior

Angular, Django, Laravel, Next, Nuxt, Rails, SvelteKit, and Vue are represented by the same package format while preserving their current defaults, questions, scripts, environment examples, runtime commands, shared paths, permissions, and managed resources.

Examples:

- Laravel still installs its selected PHP runtime, configures PHP-FPM, and manages its queue worker.
- Next and Nuxt still select static or application-server behavior from `is_static`.

### Placeholders are framework independent

Site setup creates one generic static placeholder. Native application services are not supplied with framework-specific placeholder applications merely so they can start before the first release.

Examples:

- A newly provisioned Django site contains no generated placeholder virtual environment or WSGI module.
- Switching `current` from the placeholder release to an application release makes ingress use the declared application backend.

## Core scenarios

### Installs a custom framework package

Rule: #local-packages-install-as-project-frameworks
Requirement: A project owner can initialize BonesDeploy from a valid local framework package.
Experiment: Run the BonesDeploy initialization boundary in a temporary project with a local static framework package containing a distinct identifier, framework template, build script, defaults, and environment examples.
Expected: Initialization succeeds and the resulting project contains the selected configuration in `infra/config.ron`, the framework template, the `infra/deployment` script, and generated build environment values from that package.
Rejects: An implementation that only accepts compiled framework names or installs the RON file without installing the package assets.
Topic: Framework extensibility

### Prepares an unknown framework from its installed definition

Rule: #installed-definitions-drive-native-provisioning
Requirement: Native provisioning behavior comes from the installed definition rather than a compiled framework-name registry.
Experiment: Create a project fixture with an installed framework whose identifier is absent from the built-in catalog, load its public provisioning context, and prepare its native runtime plan through BonesInfra.
Expected: Preparation succeeds and the resulting operation graph contains the declared static or service runtime resources without an unknown-framework error.
Rejects: An implementation that parses RON during initialization but continues dispatching provisioning through hardcoded framework names.
Topic: Framework extensibility

### Preserves representative built-in behavior

Rule: #built-ins-preserve-framework-behavior
Requirement: The shared package interpreter preserves the meaningful variation of existing frameworks.
Experiment: Initialize and prepare representative built-in packages covering static files, a reverse-proxy application service, the Next static/server choice, and Laravel PHP-FPM plus worker behavior.
Expected: Each representative produces its established defaults, scripts, runtime shape, managed services, shared paths, and permissions while using the definition embedded in `infra/config.ron`.
Rejects: A lowest-common-denominator interpreter that loses conditional modes, project processes, PHP-FPM, or framework-specific project assets.
Topic: Framework compatibility

### Rejects an unsafe framework package

Rule: #local-packages-install-as-project-frameworks
Requirement: Installing a framework package cannot write outside its permitted project destinations.
Experiment: Attempt initialization with a package whose scaffold source or destination escapes the package or project boundary.
Expected: Initialization fails before package-controlled files are installed and no escaped destination is created.
Rejects: Validation performed only after files have been copied or simple string-prefix path checks vulnerable to traversal.
Topic: Framework safety

### Uses one generic placeholder for dynamic frameworks

Rule: #placeholders-are-framework-independent
Requirement: Site setup does not require framework-specific placeholder applications.
Experiment: Prepare site and native runtime resources for representative Node, Python, Ruby, and PHP application frameworks before any real release exists.
Expected: Each uses the shared static placeholder and no framework-specific placeholder source, dependency installation, or runtime artifact is registered.
Rejects: Retaining the current `Placeholder` variants behind the new RON loader.
Topic: Framework compatibility
