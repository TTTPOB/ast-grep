from ast_grep_py import SgRoot


def test_r_language():
    root = SgRoot("increment <- function(x) x + 1", "r").root()
    node = root.find(pattern="$NAME <- function($ARG) $BODY")

    assert node
    assert node["NAME"].text() == "increment"
    assert node["ARG"].text() == "x"
