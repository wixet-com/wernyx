# Contribuir

## Autoría y responsabilidad

Quien hace un commit y lo sube es su autor y el único responsable de él, lo haya escrito a mano o con ayuda de herramientas. La IA es una herramienta, como el editor, el compilador o el linter: no es autora, coautora ni revisora.

- **Sin atribución a la IA.** Prohibido en commits, pull requests, issues y comentarios: trailers `Co-Authored-By` o `Generated-by` que nombren una IA, líneas «Generated with…» y cualquier otra mención que la presente como autora.
- **Sin acciones en nombre de la IA.** Prohibido que una IA, un bot o una app de IA (GitHub App, cuenta de servicio) cree commits, pull requests, issues, revisiones o comentarios con su propia identidad.
- **Revisar antes de enviar.** Antes de hacer commit, el autor revisa y entiende cada cambio, y responde de él como si lo hubiera escrito a mano. Si usa un agente para preparar el commit o el push, lo hace a petición suya, con su identidad de git y después de haber visto el cambio.

Las reglas para agentes de programación están en «Autoría» de [`AGENTS.md`](AGENTS.md).

### Comprobación

Después de clonar, ejecutar una vez `just hooks`: activa el hook `.githooks/commit-msg`, que rechaza el commit si su mensaje atribuye el cambio a una IA o si el autor o el committer es una IA o un bot. `Co-Authored-By` entre personas sigue permitido. `just authorship` aplica la misma comprobación a todos los commits de la rama, y forma parte de `just release-check`.

Un hook local se puede saltar con `git commit --no-verify`: no hacerlo. Si aparece un asistente o un bot que la lista no reconoce, añadirlo a la variable `ai` del hook.
