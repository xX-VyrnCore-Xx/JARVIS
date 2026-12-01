import unittest

import jarvis_cognition


class Smoke(unittest.TestCase):
    def test_tech_stack_001_python_toolchain(self):
        self.assertEqual(jarvis_cognition.ping(), "pong")


if __name__ == "__main__":
    unittest.main()
