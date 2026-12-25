# The orientation decision (docs/console-face.md 5s): the first frame after a start must not wait for a tilt. Run: python3 test_tilt.py (from this folder)
import unittest, tilt as orient
R = 1.5
class Orient(unittest.TestCase):
    def test_a_device_lying_flat_at_the_start_gets_the_default_so_the_first_frame_is_drawn(self):
        self.assertEqual(orient.decide(0.0, 0.0, None, R), orient.DEFAULT)
        self.assertEqual(orient.decide(None, None, None, R), orient.DEFAULT)
        self.assertEqual(orient.decide(0.3, 0.3, None, R), orient.DEFAULT, 'no dominant axis')
    def test_a_flat_device_keeps_the_orientation_it_had(self): self.assertEqual(orient.decide(0.0, 0.0, ('portrait', 2), R), ('portrait', 2))
    def test_a_dominant_axis_decides_as_before(self):
        self.assertEqual(orient.decide(9.0, 0.5, None, R), ('landscape', 3)); self.assertEqual(orient.decide(-9.0, 0.5, None, R), ('landscape', 1))
        self.assertEqual(orient.decide(0.5, 9.0, None, R), ('portrait', 2)); self.assertEqual(orient.decide(0.5, -9.0, None, R), ('portrait', 0))
if __name__ == '__main__': unittest.main()
