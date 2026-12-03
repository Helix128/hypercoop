from normalize import normalize


def display(value: str) -> str:
    return normalize(value) or "(empty)"
