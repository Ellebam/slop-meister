package badge

import "testing"

func TestDescribe(t *testing.T) {
	if Describe("a") != "badge a" {
		t.Fatal()
	}
}
