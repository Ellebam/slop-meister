package camera

import "testing"

func TestDescribe(t *testing.T) {
	if Describe("a") != "camera a" {
		t.Fatal()
	}
}
