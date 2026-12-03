# Implementation fixture

Copy these files to a scratch directory for each policy and repetition. C08 assigns `normalize.py` and `priority.py` to distinct owners. Implement `normalize` to strip surrounding whitespace and preserve case. Implement `priority` to map the exact strings `urgent`, `normal` and `low` to 3, 2 and 1. All other strings return 0. Run integration checks from the scratch directory.

For C09 start from the C08 solution and change `normalize` to strip and apply Python's Unicode lowercase. Change the adapter display contract so empty normalized inputs return an empty string. Validate whitespace, Unicode casing and empty input across both modules. Schedule the adapter change after the normalizer or give both to one owner.
