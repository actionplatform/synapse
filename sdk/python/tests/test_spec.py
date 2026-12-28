import unittest

from synapse import Cluster, Unschedulable
from synapse.spec import Spec, cores, labels, memory_mb, read_inputs

NODE = {"state": "online", "memory_mb": 1024, "cpus": 4, "labels": ["linux"], "shell": False}


class MemoryTest(unittest.TestCase):
    def test_reads_units(self):
        self.assertEqual(memory_mb("256MB"), 256)
        self.assertEqual(memory_mb("2g"), 2048)
        self.assertEqual(memory_mb("1GiB"), 1024)
        self.assertEqual(memory_mb("1k"), 1)
        self.assertEqual(memory_mb(128), 128)
        self.assertEqual(memory_mb(None), 0)

    def test_refuses_nonsense(self):
        for value in ("lots", "12XB", "-1", 0):
            with self.assertRaises(ValueError):
                memory_mb(value)


class KeyTest(unittest.TestCase):
    def test_ignores_input_order(self):
        spec = Spec(module_sha="a", memory_mb=64)

        self.assertEqual(spec.key({"a": b"1", "b": b"2"}), spec.key({"b": b"2", "a": b"1"}))

    def test_changes_with_module_input_and_resources(self):
        spec = Spec(module_sha="a", memory_mb=64)
        keys = {
            spec.key({"a": b"1"}),
            spec.key({"a": b"2"}),
            spec.key({"b": b"1"}),
            Spec(module_sha="b", memory_mb=64).key({"a": b"1"}),
            Spec(module_sha="a", memory_mb=128).key({"a": b"1"}),
            Spec(module_sha="a", memory_mb=64, timeout=1).key({"a": b"1"}),
        }

        self.assertEqual(len(keys), 6)


class PlacementTest(unittest.TestCase):
    def test_accepts_a_node_that_fits(self):
        Spec(memory_mb=1024, runs_on=("linux",)).require_node([NODE])

    def test_refuses_what_no_node_serves(self):
        Spec(disk_mb=10).require_node([NODE])
        Spec(disk_mb=10).require_node([{**NODE, "usage": {"disk_total_mb": 10}}])

        with self.assertRaisesRegex(Unschedulable, "11 MB of disk"):
            Spec(disk_mb=11).require_node([{**NODE, "usage": {"disk_total_mb": 10}}])

        for spec in (Spec(memory_mb=2048), Spec(runs_on=("gpu",)), Spec(command="true")):
            with self.assertRaises(Unschedulable):
                spec.require_node([NODE])

    def test_ignores_lost_nodes(self):
        with self.assertRaises(Unschedulable):
            Spec().require_node([{**NODE, "state": "lost"}])

    def test_one_core_per_task(self):
        with self.assertRaises(Unschedulable):
            cores(2)

    def test_a_required_tool_must_be_on_the_node(self):
        spec = Spec(command="go test", requires=("go",))
        node = dict(NODE, shell=True)

        self.assertFalse(spec.feasible(node))
        self.assertTrue(spec.feasible(dict(node, tools=[{"name": "go", "version": "1.22.1"}])))
        self.assertNotIn("requires", Spec(command="ls").payload("job", []))

    def test_an_image_needs_docker(self):
        self.assertEqual(labels("linux", "alpine"), ("docker", "linux"))


class InputTest(unittest.TestCase):
    def test_takes_pairs_and_dicts(self):
        self.assertEqual(read_inputs(("a", b"1")), {"a": b"1"})
        self.assertEqual(read_inputs({"a": b"1"}), {"a": b"1"})

    def test_refuses_unsafe_and_repeated_names(self):
        for value in (("../a", b""), ("", b""), [("a", b"1"), ("a", b"2")]):
            with self.assertRaises(ValueError):
                read_inputs(value)


class TokenTest(unittest.TestCase):
    def test_refuses_a_join_token(self):
        with self.assertRaises(ValueError):
            Cluster(token="syn_join_" + "a" * 64)

    def test_does_not_show_the_token(self):
        self.assertNotIn("secret", repr(Cluster(token="secret-token")))


if __name__ == "__main__":
    unittest.main()
