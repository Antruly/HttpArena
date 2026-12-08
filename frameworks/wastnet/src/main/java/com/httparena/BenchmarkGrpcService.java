package com.httparena;

import benchmark.Benchmark.SumReply;
import benchmark.Benchmark.SumRequest;
import io.github.wycst.wastnet.http.annotation.GrpcMethod;
import io.github.wycst.wastnet.http.annotation.GrpcService;

/**
 * unary-grpc / unary-grpc-tls: {@code benchmark.BenchmarkService/GetSum}, scanned into the same
 * AnnotationRouterHandler as the HTTP controllers.
 * <p>
 * Messages are the protoc-generated {@code benchmark.Benchmark} types; their (de)serialization
 * goes through protobuf-java via the marshallers registered in {@link Main}.
 */
@GrpcService("benchmark.BenchmarkService")
public class BenchmarkGrpcService {

    /** benchmark.SumRequest{int32 a = 1; int32 b = 2} in, benchmark.SumReply{int32 result = 1} out. */
    @GrpcMethod("GetSum")
    public SumReply getSum(SumRequest request) {
        return SumReply.newBuilder()
                .setResult(request.getA() + request.getB())
                .build();
    }
}
