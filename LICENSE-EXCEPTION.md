# RustPress Plugin and Theme Exception, version 1.0

RustPress is licensed under the GNU Affero General Public License, version 3 only
(AGPL-3.0-only; see `LICENSE`). This exception is an additional permission under section 7 of
that license, given by the copyright holders of RustPress.

## 1. Definitions

"RustPress" means the program in this repository and its releases.

"Extension Interfaces" means the ways RustPress lets other software extend it: the plugin
protocol and host operations (`bundled/sdk/PROTOCOL.md`); hooks, filters and actions; the REST
and MCP interfaces; the template language, template context, theme files and theme options; the
block format; and the WordPress-compatible functions RustPress offers to plugins and themes.

"Interface Materials" means the plugin SDKs (`sdk/` and `bundled/sdk/`), the starter themes,
example plugins and project templates RustPress copies into new themes or plugins, and code or
text that RustPress's AI agents write into a theme or plugin project.

"Plugin or Theme" means a work that runs with RustPress only through the Extension Interfaces
and is not itself a modified version of RustPress or of any part of it other than Interface
Materials.

## 2. Permission

You may create, use, modify, convey and offer over a network a Plugin or Theme under terms of
your choice, including proprietary terms, and include Interface Materials in it, modified or
not, under those same terms. The AGPL does not apply to a Plugin or Theme because it uses the
Extension Interfaces, includes Interface Materials, or is combined with RustPress when it runs.

## 3. What stays under the AGPL

RustPress itself, and any modified version of it, stays under AGPL-3.0-only, including section
13 (offering the source to people who use a modified version over a network). This exception
does not change the license of third-party code a Plugin or Theme contains (for example code
taken from a WordPress plugin or theme, which keeps its own license).

## 4. Modified versions

If you modify RustPress, you may extend this exception to your version, but you are not obliged
to. If you do not, delete this exception from your version.

## 5. Commercial license

Witsberry also offers RustPress under a separate commercial license, for those who want to
modify RustPress and offer it over a network or in a product without the obligations of the
AGPL. This exception is not needed for, and does not replace, that license.
