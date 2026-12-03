# Kickoff de HyperCoop

**Estado:** 0.1.0-dev ([validación](docs/benchmarks/status.md)) · **Proyecto:** HelixAI / HyperCoop

HyperCoop organiza una mesa redonda de subagentes nativos dentro de la sesión actual de Claude Code, Codex o Antigravity. Busca completar trabajo verificable con menos tiempo y menos intervenciones del usuario. Para conseguirlo, explora en paralelo con modelos rentables y concentra el razonamiento más costoso en preguntas que pueden cambiar el resultado.

## Alcance y decisiones de partida

- Cada corrida pertenece a un solo cliente. El coordinador, los investigadores, los evaluadores y cualquier implementador usan herramientas de delegación de ese cliente. Quedan fuera los puentes, subprocessos y fallbacks hacia otros clientes, incluso ante falta de cuota o capacidades.
- Está prohibido usar Antigravity desde Codex o Claude, incluido `agy -p`. La prohibición cubre herramientas, subagentes, intermediarios y el uso de credenciales o beneficios de la suscripción de Antigravity. Las pruebas de Antigravity requieren una sesión separada, iniciada directamente por el usuario en su cliente oficial. [Instrucciones del repositorio](AGENTS.md)
- El método es portable. La configuración, los permisos, el catálogo y el control de ejecución son propios de cada cliente. La compatibilidad completa requiere pruebas en los tres.
- La investigación precede al plan. Para una tarea mecánica puede bastar con verificar el contexto inmediato. Para una decisión importante se contrastan fuentes y se pide feedback directo sobre la visión inicial y su alternativa más fuerte.
- El MVP evalúa decisiones en modo lectura. La implementación delegada y la distribución como plugin se incorporan cuando sus pruebas de aceptación lo justifiquen.
- Hypercompact es un proyecto hermano y una integración opcional. HyperCoop debe poder ejecutarse por sí solo. Su combinación se evalúa dentro del mismo cliente mediante corridas comparables.

**Hipótesis de arranque:** una skill con delegación nativa ofrece la forma más pequeña de probar el flujo. Codex es el primer piloto propuesto. Las pruebas de capacidad de Claude Code y Antigravity pueden comenzar en paralelo y se ejecutan en sesiones separadas.

## Estructura del repositorio

HyperCoop sigue las convenciones de Hypercompact. `README.md` es la entrada del proyecto, `AGENTS.md` contiene las reglas para agentes y `KICKOFF.md` conserva el alcance y el roadmap. En R07, la primera skill se incorpora en `skills/hypercoop/SKILL.md`. Los resultados del benchmark van en `docs/benchmarks/` cuando existan. Si R14 justifica un ejecutable Go, `ARCHITECTURE.md` documentará los puntos de entrada en `cmd/` y la separación entre `internal/domain/`, `internal/application/` e `internal/adapters/` según las responsabilidades implementadas.

## Experiencia de una corrida

1. **Encuadrar.** Registrar objetivo, postura inicial cuando exista, restricciones, criterios de decisión, profundidad de investigación y presupuesto. Preguntar solo si la respuesta cambia materialmente la decisión o hace falta autorización.
2. **Investigar.** Abrir ramas independientes tan pronto tengan contexto suficiente. Para capacidades actuales, consultar documentación y versión instalada. Para eficacia, examinar papers, métodos y evaluaciones. Para comportamiento de un repo, preferir código, pruebas y reproducciones. Los issues aportan experiencias concretas. Cada hallazgo lleva fuente, alcance, límites y relevancia.
3. **Pedir dos evaluaciones directas.** A recibe la propuesta original y evalúa fortalezas, fallos y condiciones de éxito. B recibe el mismo problema, restricciones, criterios y evidencia común. Formula la mejor alternativa viable y la somete al mismo examen. B desconoce la opción preferida por el usuario y la evaluación de A. Las ramas no intercambian mensajes durante esta pasada. Pueden traer fuentes adicionales verificables.
4. **Contrastar.** El coordinador conserva las evaluaciones originales y comprueba los hechos decisivos. Usa los mismos criterios para ambas, con nombres de modelos ocultos cuando sea viable. Pondera la calidad de la evidencia, identifica desacuerdos y, si una duda verificable puede cambiar el veredicto, encarga una comprobación focalizada. Evita decidir por votación.
5. **Entregar.** Dar la recomendación, el mejor argumento contrario, evidencia decisiva, incertidumbre y qué hallazgo cambiaría la decisión. Mostrar el registro de enrutamiento y las mediciones cuando el usuario las solicite. Si el presupuesto se agota, entregar los resultados parciales con los huecos identificados.

Ejemplo de primera corrida: decidir entre empaquetar HyperCoop como skill o como plugin con hooks. Una rama revisa documentación y capacidades nativas, otra analiza fricción de instalación y mantenimiento. Las dos evaluaciones contrastan ambas opciones con los mismos criterios. Si la decisión depende de un hook específico, el coordinador encarga verificarlo en el cliente actual.

## Swarming y enrutamiento

El coordinador divide por independencia, alcance y criterio de cierre. Lanza en paralelo todo lo que esté listo y quepa en los límites del cliente, en vez de esperar a que termine una tanda completa. Junta tareas que comparten casi todas sus lecturas. Una cadena estrecha de dependencias queda en un mismo agente. Los trabajadores reciben objetivo, contexto mínimo, herramientas autorizadas, entregable, comprobación y límite. El coordinador conserva la propiedad de la síntesis y de los despachos. El piloto usa delegación de un nivel.

La selección filtra por permisos, capacidades, modelos disponibles y límites del usuario. Después considera complejidad, riesgo, posibilidad de comprobar el resultado y costo esperado hasta completarlo. Estos perfiles son preferencias iniciales del proyecto. Los identificadores, niveles efectivos, disponibilidad por cuenta y costos se verifican en el cliente.

| Cliente | Exploración y tareas verificables | Implementación y diagnóstico | Decisiones y síntesis difícil |
| --- | --- | --- | --- |
| Codex | GPT-6 Luna en Medium para lo sencillo, High cuando hay más evidencia o condiciones que cruzar. Esfuerzo superior solo con configuración explícita y evidencia de beneficio. | GPT-6.1 Terra en Medium. High para integración, fallos difíciles y mayor riesgo de regresión. | GPT-6.2 Sol hasta Medium por defecto. |
| Claude Code | Haiku 5.5 para exploración y trabajo mecánico. | Sonnet 5.5 para implementar, probar y depurar. | Opus 5.5 para razonamiento y síntesis. |
| Antigravity | Flash/Hydrogen con esfuerzo moderado. | Flash/Hydrogen con mayor esfuerzo si lo permite el perfil. | Pro/Neon para decisiones e incertidumbre importante. |

- Si la dificultad es volumen, considerar subir el esfuerzo del modelo barato. Si hace falta reproducir o cambiar código, elegir el perfil de implementación. Si el problema es decidir entre hipótesis plausibles, usar el perfil de razonamiento.
- Dar a las dos posturas el mismo presupuesto inicial. Un ejemplo en Codex sería usar varios Luna para investigar, dos Terra con el mismo esfuerzo para evaluar por separado y Sol en Medium si sigue abierta una decisión material.
- Ajustes del usuario: profundidad de investigación, autonomía, concurrencia, tiempo, cuota o presupuesto medible, modelos permitidos y esfuerzo máximo. Prevalecen la configuración del usuario y los límites efectivos del cliente.
- Registrar cliente, rol, modelo y esfuerzo solicitados, valores efectivos si están disponibles, motivo, tiempo y uso disponible. Marcar explícitamente los valores desconocidos. Distinguir costo facturado, estimación API y consumo de cuota.
- Ante un fallo, reintentar solo con una corrección concreta, como más contexto, mayor capacidad o una rama de alcance menor. Si falta un modelo, usar un fallback permitido del cliente actual, heredar si la política lo admite o informar que esa rama queda bloqueada. Cancelar ramas redundantes cuando el cliente lo permita y evitar despachos nuevos cuando la evidencia o el presupuesto ya alcanzaron su límite.

## Roadmap y backlog

Cada fila es una tarea rastreable. Las dependencias identifican el camino de implementación. Los pilotos de compatibilidad pueden comenzar con casos de solo lectura mientras se diseña el flujo común.

| ID | Tarea | Depende de | Evidencia de cierre |
| --- | --- | --- | --- |
| R01 | Fijar alcance, escenarios de uso, perfiles y definición de resultado verificable. | Kickoff | Criterios y exclusión de coordinación entre clientes registrados. |
| R02 | Probar delegación nativa en Codex. Registrar versión, disponibilidad, paralelismo, contexto limpio, modelo, esfuerzo, permisos, cancelación y métricas. | R01 | Matriz de capacidades con una corrida local observada y diferencias entre solicitado y efectivo. |
| R03 | Hacer la misma prueba en Claude Code, incluyendo subagentes y comparación con equipos nativos si la cuenta los ofrece. | R01 | Matriz equivalente y modo recomendado para el piloto. |
| R04 | Hacer la misma prueba en una sesión oficial de Antigravity iniciada directamente por el usuario. Confirmar alias de modelo, control disponible por subagente y límites. | R01 | Matriz equivalente y degradaciones documentadas. |
| R05 | Preparar corpus y rúbrica de evaluación. Incluir tareas chicas, investigación amplia, propuesta acertada, preferencia errónea, evidencia insuficiente, fuentes duplicadas, dependencias secuenciales y casos de implementación con pruebas ocultas. | R01 | Casos con evidencia esperada, criterios de corrección y costos de error. |
| R06 | Evaluar un agente y dos ramas con modelo fijo para establecer referencias iniciales por cliente. Fijar umbrales de aceptación antes de comparar el router. | R05 y prueba de capacidad del cliente correspondiente (R02, R03 o R04) | Resultados por caso y umbrales de tiempo, calidad y presupuesto acordados para ese cliente. |
| R07 | Escribir la skill base, el formato del encargo y la salida de evidencia. Preparar el mapeo de delegación del primer cliente. | R02, R05 | Un usuario puede iniciar una mesa y obtener un resultado legible sin configuración externa. |
| R08 | Implementar en el piloto ramas de investigación independientes, límites de concurrencia y contexto mínimo. Añadir deduplicación de fuentes y entrega parcial. | R07 | Ramas solapadas en el tiempo, fuentes repetidas identificadas y prueba de respuesta ante falta de cupos. |
| R09 | Implementar evaluación directa, contrapropuesta y síntesis con verificación focalizada. Probar independencia, simetría y persistencia del desacuerdo. | R07, R08 | Una postura errónea puede ser refutada, una acertada sobrevive y un caso incierto conserva la incertidumbre. |
| R10 | Aplicar perfiles de modelos, topes de esfuerzo, límites del usuario y fallbacks del cliente. | R02, R07 | Registro de selección razonada y casos probados de modelo inválido, herencia y cuota agotada. |
| R11 | Probar parada, cancelación, permisos de solo lectura y fallos parciales. Añadir registro mínimo por corrida con retención local configurable si hace falta. | R08–R10 | Falla de una rama reproducible, salida parcial útil y ningún despacho fuera del cliente. |
| R12 | Portar la skill y el mapeo a Claude Code y Antigravity. Probar instrucciones de instalación y capacidades degradadas por versión o cuenta. | R03, R04, R11 | Una mesa completa desde cada cliente, con resultados y límites documentados. |
| R13 | Comparar políticas de concurrencia y enrutamiento. Probar un solo agente, mesa fija, mesa con rutas por rol y escalada. Acotar la comparación a un mismo cliente por corrida. | R06, R11, R12 | Calidad, latencia, cuota y vueltas por tipo de tarea, con repeticiones y decisión de política. |
| R14 | Comparar uso manual, skill y plugin. Prototipar helper local o MCP solo si existe una carencia reproducida de activación, control o registro. | R11, R12 | Decisión de empaquetado con prueba de instalación, mantenimiento y control efectivo. |
| R15 | Evaluar implementación delegada. Definir propiedad de archivos, dependencias, aislamiento de escrituras y revisión final con pruebas integradas. | R13 | Una tarea paralelizable y una interdependiente completadas sin conflictos de escritura y con regresiones verificadas. |
| R16 | Comparar HyperCoop con y sin Hypercompact en el mismo cliente y con el mismo corpus. Revisar que los paquetes de evidencia preserven citas, restricciones y desacuerdo. | R12, R13 | Medición pareada de calidad, tiempo y cuota. Decisión sobre integración opcional. |
| R17 | Preparar primera versión. Documentar perfiles, compatibilidad, casos de uso, instalación, actualización, salida de errores y resultados del benchmark. | R12–R14 | Instalación reproducible en los tres clientes, políticas visibles y limitaciones probadas. |

**Hitos.** Descubrimiento y referencia en R01–R06. MVP en modo lectura en R07–R11. Compatibilidad y validación en R12–R14. Implementación delegada e integración con Hypercompact se pueden evaluar después del MVP, en paralelo cuando sus dependencias estén listas. R17 publica la primera versión de la mesa validada. El alcance de esa versión depende del resultado de las pruebas.

## Alternativas y pruebas de decisión

| Decisión | Alternativas | Prueba y criterio |
| --- | --- | --- |
| Entrada | Skill invocada a pedido, plugin nativo con descubrimiento o hooks, helper CLI local, MCP local. | Medir activación correcta, instalación y control en los tres clientes. CLI o MCP se limitan a funciones auxiliares dentro del flujo del cliente actual. |
| Delegación | Subagentes nativos aislados, equipo nativo donde exista, un solo agente para tareas pequeñas o modo degradado. | Comparar independencia, concurrencia, permisos y latencia. La primera evaluación requiere aislamiento aunque el cliente permita comunicación posterior. |
| Control del flujo | Instrucciones en skill, pasos verificables con apoyo local, control nativo del cliente donde exista. | Probar si se respetan presupuesto, modelo e independencia. Añadir control ejecutable donde haya incumplimientos repetibles. |
| Paralelismo | Límite fijo, despacho al liberar dependencias con límite configurable, adaptación por cuota y tiempos observados. | Medir camino crítico, duplicación, saturación, tiempo de síntesis y trabajo descartado. Empezar con límites pequeños y elevarlos si el resultado mejora. |
| Política de modelos | Modelo fijo, selección por rol, selección por rol con escalada, router aprendido con datos de corridas. | Comparar calidad y recursos hasta el resultado. Entrenar un router solo si hay datos representativos y las reglas simples pierden de forma consistente. |
| Contraste | Dos informes independientes, revisión cruzada breve tras fijar ambos, verificador focalizado, síntesis con o sin anonimización. | Alternar orden y nombres visibles. Medir detección de errores, sesgo hacia la postura inicial, falsos empates y cambios sin evidencia nueva. |
| Fuentes | Búsqueda local, documentación oficial, papers y datos primarios, combinación proporcional al tipo de pregunta. | Medir exactitud y cobertura de afirmaciones decisivas. Deduplicar fuentes que repiten el mismo origen. |
| Configuración | Defaults del cliente, preferencias del usuario, ajustes por proyecto o corrida. | Comprobar precedencia, cambios reversibles y claridad ante un ajuste incompatible. |
| Intervención | Autonomía dentro del encargo, aprobación única antes de ejecutar, consultas focalizadas por impacto. | Medir vueltas del usuario y errores por supuestos ambiguos. La revisión de un agente no cambia los permisos concedidos. |
| Estado | Salida visible en sesión, resumen local mínimo, registro persistente para corridas largas. | Probar recuperación y trazabilidad. Guardar lo mínimo necesario y evitar incluir credenciales o contenido sensible por defecto. |
| Escritura | Agente único, propiedad de archivos disjuntos, worktrees aislados. | Probar conflictos y reversión en cambios dependientes. Integrar solo tras verificar las pruebas del resultado conjunto. |
| Hypercompact | Uso independiente, uso conjunto opcional. | Comparación pareada con la misma política y el mismo cliente. Medir si conserva la calidad de evidencia y reduce recursos. |

## Evaluación y criterios de salida

- **Calidad.** Exactitud de afirmaciones materiales y de sus citas, cobertura de criterios, errores detectados, calidad de la alternativa, incertidumbre bien calibrada y pruebas integradas cuando haya código.
- **Tiempo.** Medir de la solicitud al resultado verificado. Registrar el camino crítico, arranque, lecturas duplicadas y síntesis. Comparar medianas y dispersión. Añadir percentiles altos cuando haya suficientes corridas.
- **Rentabilidad.** Comparar cuota, costo disponible, reintentos, escaladas y correcciones que deja el resultado. Reportar por tipo de tarea y cliente con versiones, cuenta o modalidad de cuota y políticas de esfuerzo registradas.
- **Experiencia.** Medir vueltas e intervenciones del usuario, decisiones revertidas por falta de evidencia y utilidad de resultados parciales.
- **Diseño experimental.** Repetir con los mismos casos y herramientas, alternar orden de presentación, evaluar con referencias o pruebas ocultas y comparar salidas sin nombres de modelos cuando sea viable. La comparación entre clientes se hace después de las corridas y usa el mismo corpus. Cada ejecución permanece aislada.
- **Salida del MVP.** La mesa entrega dos evaluaciones independientes, fuentes verificables y una síntesis que conserva desacuerdos materiales. Puede explicar cada ruta efectiva conocida, se mantiene dentro del cliente y respeta el presupuesto que ese cliente permita aplicar. Los límites de telemetría o control se muestran en el resultado. Si falla una rama, el informe parcial identifica la evaluación faltante. En Codex, la salida se valida con su propia referencia de R06 y las pruebas de R07–R11.
- **Salida de la primera versión.** Los tres clientes cumplen el flujo básico. La política agresiva se activa donde mejora tiempo o calidad dentro de los umbrales fijados en R06. Los trabajos pequeños y las cadenas secuenciales tienen una ruta proporcional. Una mejora de velocidad con errores materiales adicionales requiere ajustar la política y volver a evaluar.

## Fuentes de partida

- Superpowers aporta diseño explícito, revisión y verificación. Sus reportes de uso motivan medir el tiempo y costo de revisiones repetidas. [Superpowers](https://github.com/obra/superpowers) · [Reporte sobre costo de revisión](https://github.com/obra/superpowers/issues/1120)
- SuperLite aporta contratos acotados, dependencias y selección por tarea. Sus resultados de velocidad y robustez vienen de sus propios benchmarks, con muestras y versiones limitadas. [SuperLite](https://github.com/iha2/superlite) · [Benchmark](https://github.com/iha2/superlite/blob/main/docs/benchmark-report.md)
- Los estudios sobre escalado y modos de fallo motivan condicionar el paralelismo a la forma de la tarea y verificar el trabajo integrado. [Towards a Science of Scaling Agent Systems](https://research.google/blog/towards-a-science-of-scaling-agent-systems-when-and-why-agent-systems-work/) · [Why Do Multi-Agent LLM Systems Fail?](https://arxiv.org/abs/2503.13657)
- La evidencia sobre complacencia con el usuario y entre agentes motiva evaluar posturas de forma independiente y comprobar los hechos decisivos. [Towards Understanding Sycophancy in Language Models](https://arxiv.org/abs/2310.13548) · [CONSENSAGENT](https://aclanthology.org/2025.findings-acl.1141/)
- Las ventajas de orquestar investigación amplia y enrutar por costo dependen del contexto de evaluación. [Sistema de investigación de Anthropic](https://www.anthropic.com/research/multi-agent-research-system) · [RouteLLM](https://arxiv.org/abs/2406.18665)
