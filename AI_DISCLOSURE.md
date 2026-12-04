All commited code is in all cases at least reviewed and commit by a human person. 
AI have never been allowed to, nor will ever be allowed to, work autonomously in this repository regardless of the triviality or repetitiveness of the task at hand

I take full responsibility for the safety and soundness of the programming of lithia. 

AI has been used, and will continue to be used on the following elements:
Maintaning the 4 test suites (Miri, Loom, TLA+, and unit)
CI/CD 
Litterature reviews 
Benchmarking
Isolated optimizations 
Building the proc macro parser for node! (this is not a compiler project)
Anything python

AI has not been used, and will not be used on the following elements:
All decisions about adoption of research findings
All decisions about testing methodology and verification approach
All decisions about lithias design, API, implementation, and roadmap
All decisions about implementation specifics and approaches

Of The Implementation Itself:
About 80% of initial Rust programming has been done by me. I picked up Rust specifically for lithia, as it was the only language that allowed me to build it to the standard I wanted it.
In other words, about 20% of the implementation has been provided by an AI, and I frankly need my little coding intern or else Ill never get to what I actually wanted to build:
A DAW. 
Given that I am not that well versed in Rust, some of my programming has later been replaced in the name of performance. This is the case as can be seen in the performance gains from v1.0.0-rc1 to v1.0.0-rc2
I am not one to say no to a 20+% reduction in scheduling overhead because I dont understand how to make lifetimes do what I want them to. (Give me 10 years of experience with Rust more and maybe I can compete with Sycamore...)