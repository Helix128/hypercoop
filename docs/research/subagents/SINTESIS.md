# Subagentes: roles vs briefs, por proveedor (GPT 6+, Claude 5+, Gemini 4+)

Fecha: 2026-12-12. Base: artefactos T001–T004 (`.hypercoop/artifacts/`), auditados por Opus en contexto limpio (T004 pendiente de su auditoría final). Casi toda cifra de proveedor es **vendor-presented**, sin réplica.

## Conclusión corta

1. **"Rol especifico" no es una palanca de precisión.** Los papers dan resultados nulos o negativos en exactitud (Zheng 2311.10054; Basil 2512.05858). Un persona baja el cumplimiento estricto de instrucciones 17–30 pp en 8 modelos, incluidos GPT-5.4 y Sonnet 4.6 (Ji 2611.31264). Contraejemplo: Mullens/Shen 2603.20225, un único modelo, preprint.
2. **Ninguna fuente prueba personas en GPT 6+, Claude 5+ ni Gemini 4+.** Solo Eliav (2607.19257) incluye un modelo de esa generación (Sonnet 5), y mide límites de número de reglas, no personas. Lo anterior es evidencia de modelos viejos.
3. **Los tres proveedores empujan lo mismo:** brief por tarea (objetivo, límites, criterio de "hecho", formato de salida), herramientas acotadas, contexto aislado y resumen + puntero de vuelta. Un rol de una línea es inocuo y sirve para enrutar (`description`), pero ningún doc dice que sustituya al brief.
4. **Lo que sí vale de separar roles es el aislamiento**, no el texto del rol: QA en contexto limpio sin trazas del worker, research en contexto fresco, herramientas por rol. La evidencia de revisión fresca es débil pero coherente (Song 2610.01471: un revisor de otro modelo no mejora significativamente el F1 frente a una sesión fresca del mismo modelo, aunque encuentran errores parcialmente distintos).
5. **Multi-agente a igual presupuesto de cómputo no gana** en los estudios abiertos (Tran/Kiela 2604.02460 y otros, modelos 2025). Anthropic reporta +90,2 % con ~15x tokens (Opus 4, vendor). Paraleliza lectura/investigación; escritura acoplada en un solo hilo (coincide con `S+V`).

## Por proveedor

### Anthropic (Claude 5+) — T001, confianza media; persona: baja
- El subagente solo ve el string del prompt del padre; restablecer reglas y rutas ahí. `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH`, concurrencia y `max_budget_usd` son límites reales; el prompt "solo orienta".
- Los modelos 5.x son literales: un persona con umbral ("sé conservador", "solo alta severidad") recorta la exhaustividad. Evitar umbrales en el rol.
- **Opus 5.x**: delega de más y sobre-verifica. Añadir texto "delega solo tareas grandes e independientes" y quitar "usa un subagente para verificar". Defecto effort: Opus 5 `high`, Opus 5.5 `medium`.
- **Fable 5.x**: orquestador/planificador; delega solo si se le invita. Un texto de coste en la descripción de la herramienta casi redujo a la mitad los subagentes. Effort `high`. Fable 5 recomienda verificadores de contexto fresco (conflicto con Opus 5 arriba).
- **Sonnet 5.x**: worker general en `medium` (bien especificado) o `high`; en `xhigh/max` lanza revisores solos, así que añadir "no lances revisores salvo que se pidan" (~1/3 menos coste, vendor).
- **Haiku 5.5**: workers acotados y de solo lectura en `medium`; `low` en prompts largos se salta pasos. Sin guía como orquestador.
- Si un subagente se queda sin `model`, hereda el del padre: fijarlo explícito.

### OpenAI (GPT 6+) — T002, confianza media-baja; persona: baja
- Modelos vigentes en la página oficial: `gpt-6.3-astra`, `gpt-6.2-sol`, `gpt-6.1-terra`, `gpt-6-luna` (etiquetas de versión inconsistentes entre páginas; fiarse de la página de modelos).
- Codex: "los mejores agentes custom son estrechos y con criterio": un trabajo, superficie de herramientas acorde, instrucciones que eviten derivar. El prompt debe decir cómo repartir, si esperar y qué resumen devolver. Sandbox y MCP se heredan; las instrucciones **no** crean un sandbox de solo lectura.
- **Astra**: complejo/investigación entre servicios; recetas muy detalladas pueden estorbar; sobre-honra prohibiciones y puede parar pronto: definir "hecho" y qué decisiones puede tomar sola. **Sol**: por defecto del día a día. **Luna**: tareas estrechas y repetibles; si se elige explícitamente, empezar en `high`.
- Agents SDK: `as_tool` con `parameters` estructurados y `custom_output_extractor` para contratos de salida; handoff solo si el especialista asume el resto del turno.
- Sin guía oficial de verbosidad ni de personas. "Astra como orquestador" es inferencia nuestra.

### Google (Gemini 4+) — T003, confianza media; persona: baja
- Vigentes: `gemini-4-carbon`, `-neon`, `-hydrogen` (+ live). Argon deprecado el 15-dic.
- Patrón oficial: Carbon/Neon orquestan y verifican; **Hydrogen** como workers paralelos. Thinking: Carbon `low|medium|high` (def. `medium`); Neon/Hydrogen def. `high`, soportan `xhigh` (puede sobrepensar). Usar el nivel más bajo que pase tus evals.
- Brief de Antigravity /swarm: qué posee, qué no debe tocar y qué es "hecho"; un verificador por 2–4 workers; el coordinador no hace trabajo técnico.
- Gemini CLI: definir `tools` explícito (si se omite, hereda todas); subagentes no anidan; avisa de conflictos con ediciones paralelas.
- Quitar `temperature/top_p/top_k`; Carbon necesita `max_output_tokens` **≥ 65.536** (el artefacto decía 32.768: error corregido por el auditor).
- Escalada Hydrogen → Neon es inferencia; solo Neon → Carbon está documentada.

## Cambios propuestos a los blueprints de Hypercoop

1. **Plantilla de brief por despacho** (no persona): objetivo; contexto inline necesario; alcance y no-objetivos; herramientas/archivos permitidos; contrato de salida (artefacto + resumen ≤150 palabras + ruta); criterios `AC-XXX`; condición de parada/"hecho".
2. **Rol de una línea funcional**, sin umbrales ni backstory ("researcher de solo lectura"). Mantener `description` corta para enrutar.
3. **Overlays por cliente/modelo** en `[roles.<id>.<client>]` (hoy solo `model` y `effort`): añadir texto opcional por modelo, p. ej. Opus 5.x "amortigua delegación, sin verificar con subagentes"; Sonnet 5.x "sin revisores"; Astra "define hecho y autonomía"; Luna/Haiku "pasos más explícitos"; Gemini "lowest thinking level".
4. **Mantener el aislamiento**: `qa-auditor` con contexto limpio, `architect` solo lectura. Hacer cumplir el solo lectura por sandbox/herramientas, no por instrucción (Codex y Claude Code lo confirman: Bash puede escribir).
5. **Caps en el harness**, no solo en el prompt: profundidad, concurrencia, presupuesto.
6. **Auditor de otro modelo/proveedor** en QA cuando exista (evidencia débil pero favorable); preferir verificación determinista (tests) antes del LLM.
7. **A/B local antes de congelar**: 20 tareas, mismo presupuesto de tokens, sin persona vs persona vs brief estructurado, por modelo. Usar `evaluate_ab`. Es la única forma de cerrar la brecha de evidencia en GPT 6/Claude 5/Gemini 4.

## Brechas honestas
- Persona en modelos de la generación objetivo: sin datos.
- Haiku 5 como worker/orquestador, Sonnet/Haiku como orquestadores, Hydrogen como worker real: sin datos más allá de posicionamiento del proveedor.
- Cognition "Multi-Agents: What's Actually Working" no se pudo leer (rate limit); puede matizar su postura de 2025.
- Muchos papers 2026 son preprints de un autor, parte solo por abstract.
